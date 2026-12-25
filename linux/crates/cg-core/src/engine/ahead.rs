//! Begins with an instruction while the user is still speaking it. The final text decides what of it counts.
//!
//! - What the first of two steps opens is opened once the second one has begun. It is kept if the final text
//!   asks for exactly that. Otherwise the window that was in front comes back there.
//! - At a pause the model is asked. Its answer is held here, where nobody sees it, and it is used only if
//!   the text and the screen are still the same.
//!
//! Dropping [`Ahead`] undoes and throws away all of it.

use super::context::Asked;
use super::early::Ran;
use super::fence::{difference, millis};
use super::hand::Hand;
use super::perform::{Check, Lead};
use super::{Shared, TurnEngine, direct};
use crate::clock::monotonic_ms;
use crate::desktop_request::{is_unfinished, opens_first};
use crate::live_observation::is_private;
use crate::models::{DesktopAction, ModelDecision, ScreenFrame, new_id};
use crate::ports::{ChunkHandler, DecisionChunk, ProviderError, WayBack};
use crate::safety::RiskTier;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, watch};
use tokio_util::sync::{CancellationToken, DropGuard};

/// Follows one instruction from its first words to its final text.
pub struct Ahead(mpsc::UnboundedSender<News>);

enum News {
    Words(String),
    Pause(String),
    GoesOn,
    Final(String, oneshot::Sender<HeadStart>),
}

/// What of an instruction is under way when its turn begins.
#[derive(Default)]
pub struct HeadStart {
    pub(super) opening: Option<(Opening, ModelDecision)>,
    pub(super) question: Option<Question>,
}

impl TurnEngine {
    /// Uses the desktop only after `settled`, and lets go of `done` once it does not use it any more.
    pub fn listen_ahead(&self, settled: CancellationToken, done: DropGuard) -> Ahead {
        let (sender, news) = mpsc::unbounded_channel();
        let listener = Listener { shared: self.0.clone(), opening: None, question: None, asked: Arc::default() };
        tokio::spawn(async move {
            let _done = done;
            settled.cancelled().await;
            listener.run(news).await;
        });
        Ahead(sender)
    }
}

impl Ahead {
    /// The user has said this so far, and may be in the middle of a word.
    pub fn hear(&self, words: &str) {
        self.tell(News::Words(words.to_owned()));
    }

    /// The user has said this and is silent.
    pub fn pause(&self, words: &str) {
        self.tell(News::Pause(words.to_owned()));
    }

    /// The user speaks again after a pause.
    pub fn go_on(&self) {
        self.tell(News::GoesOn);
    }

    /// The user has finished. What does not fit is undone by the time this returns. If it is not waited for,
    /// everything is undone.
    pub async fn finish(self, instruction: &str) -> HeadStart {
        let (sender, start) = oneshot::channel();
        self.tell(News::Final(instruction.to_owned(), sender));
        start.await.unwrap_or_default()
    }

    fn tell(&self, news: News) {
        // It listens until this is dropped, unless the runtime is shutting down.
        let _ = self.0.send(news);
    }
}

struct Listener {
    shared: Arc<Shared>,
    /// There is one at most, so that nothing goes back and forth while the user speaks.
    opening: Option<Opening>,
    question: Option<Question>,
    /// How many questions the model was sent.
    asked: Arc<AtomicUsize>,
}

impl Listener {
    async fn run(mut self, mut news: mpsc::UnboundedReceiver<News>) {
        while let Some(news) = news.recv().await {
            match news {
                News::Words(words) => self.open(&words).await,
                News::Pause(words) => {
                    self.open(&words).await;
                    self.ask(&words).await;
                }
                News::GoesOn => self.question = None,
                News::Final(instruction, reply) => {
                    let start = self.head_start(&instruction).await;
                    if let Err(HeadStart { opening: Some((opening, _)), .. }) = reply.send(start) {
                        opening.undo(&self.shared).await;
                    }
                    return;
                }
            }
        }
        self.question = None;
        if let Some(opening) = self.opening {
            opening.undo(&self.shared).await;
        }
    }

    async fn open(&mut self, words: &str) {
        if self.opening.is_some() {
            return;
        }
        let Some(what) = opens_first(words) else { return };
        if let Some((_, action)) = direct::open(what, &*self.shared.desktop).await {
            self.opening = Some(Opening::start(self.shared.clone(), action, words));
        }
    }

    async fn ask(&mut self, words: &str) {
        if self.question.as_ref().is_some_and(|question| question.instruction == words) {
            return;
        }
        self.question = None;
        if is_unfinished(words) || self.asked.load(Ordering::Relaxed) >= self.shared.config.max_questions_ahead {
            return;
        }
        let opened = match &self.opening {
            None => None,
            Some(opening) => match opening.asked_for_by(words, &self.shared).await {
                Some(decision) if !decision.done => Some(opening.result.clone()),
                // Nothing is left for the model, or it will see another screen.
                _ => return,
            },
        };
        self.question = Some(Question::ask(self.shared.clone(), words, opened, self.asked.clone()));
    }

    async fn head_start(&mut self, instruction: &str) -> HeadStart {
        let mut start = HeadStart { question: self.question.take(), opening: None };
        start.question.take_if(|question| question.instruction != instruction);
        if let Some(opening) = self.opening.take() {
            match opening.asked_for_by(instruction, &self.shared).await {
                Some(decision) => start.opening = Some((opening, decision)),
                None => {
                    start.question = None;
                    opening.undo(&self.shared).await;
                }
            }
        }
        start
    }
}

/// Something that is being opened, or is open. Dropping it stops the wait for it to come to the front.
pub(super) struct Opening {
    action: DesktopAction,
    /// It ends without a result if nothing was opened.
    result: watch::Receiver<Option<Opened>>,
    cancel: CancellationToken,
    _work: DropGuard,
}

#[derive(Clone)]
pub(super) struct Opened {
    ran: Ran,
    way_back: WayBack,
}

impl Opening {
    fn start(shared: Arc<Shared>, action: DesktopAction, words: &str) -> Self {
        let (sender, result) = watch::channel(None);
        let cancel = CancellationToken::new();
        let hand = Hand {
            shared,
            cancel: cancel.clone(),
            instruction: words.to_owned(),
            is_undoing: false,
            started_ms: monotonic_ms(),
            has_acted: Arc::default(),
        };
        let opens = action.clone();
        tokio::spawn(async move {
            if let Some(opened) = open(&hand, opens).await {
                sender.send_replace(Some(opened));
            }
        });
        Self { action, result, _work: cancel.clone().drop_guard(), cancel }
    }

    /// The decision to open it, if that is what `instruction` asks for.
    async fn asked_for_by(&self, instruction: &str, shared: &Shared) -> Option<ModelDecision> {
        let what = |action: &DesktopAction| (action.kind, action.app_name.clone());
        let decision = direct::opening(instruction, &*shared.desktop).await?;
        let fits = decision.actions.iter().map(what).eq([what(&self.action)]);
        fits.then(|| ModelDecision { actions: vec![self.action.clone()], ..decision })
    }

    /// What came of it, once it is over. `None` if it did not even begin.
    pub(super) async fn ran(mut self) -> Option<Ran> {
        opened(&mut self.result).await.map(|opened| opened.ran)
    }

    async fn undo(mut self, shared: &Shared) {
        self.cancel.cancel();
        let Some(Opened { way_back, ran }) = opened(&mut self.result).await else { return };
        shared.desktop.go_back(&way_back).await;
        if ran.performed.outcome.succeeded {
            shared.log_way_back(&self.action);
        }
        // A picture from before that shows the wrong window.
        tokio::time::sleep(shared.config.settle).await;
        shared.state().went_back_ms = Some(monotonic_ms());
    }
}

async fn opened(result: &mut watch::Receiver<Option<Opened>>) -> Option<Opened> {
    result.wait_for(Option::is_some).await.ok()?.clone()
}

async fn open(hand: &Hand, action: DesktopAction) -> Option<Opened> {
    let Hand { shared, cancel, .. } = hand;
    let on = shared.current_frame().await.ok()?;
    let may_open =
        matches!(hand.assess(&action, &on).tier, RiskTier::Safe | RiskTier::Reversible) && hand.user_quiet_left().is_zero();
    if !may_open {
        return None;
    }
    let way_back = shared.desktop.way_back(&action).await?;
    hand.live().ok()?;
    let lead = Lead { approach: false, check: Check::Never, target: None, keeps_field: false, approved: false };
    let performed = shared.perform(&action, &on, lead, cancel).await;
    Some(Opened { ran: Ran { action, on, performed, part: None, ended_ms: monotonic_ms() }, way_back })
}

/// A question to the model whose answer nobody has seen yet. Dropping it stops the model.
pub(super) struct Question {
    instruction: String,
    /// The round of the turn that it belongs to.
    round: usize,
    /// The screen it is about. It never comes if the model was not asked.
    screen: oneshot::Receiver<ScreenFrame>,
    chunks: mpsc::UnboundedReceiver<DecisionChunk>,
    answer: oneshot::Receiver<Result<ModelDecision, ProviderError>>,
    /// The answer, if it was there before the turn needed it.
    answered: Option<Result<ModelDecision, ProviderError>>,
    _work: DropGuard,
}

impl Question {
    /// `opened` is what the first step opens, which the question waits for.
    fn ask(
        shared: Arc<Shared>,
        instruction: &str,
        opened: Option<watch::Receiver<Option<Opened>>>,
        asked: Arc<AtomicUsize>,
    ) -> Self {
        let (show, screen) = oneshot::channel();
        let (write, chunks) = mpsc::unbounded_channel();
        let (reply, answer) = oneshot::channel();
        let cancel = CancellationToken::new();
        let question = Self {
            instruction: instruction.to_owned(),
            round: usize::from(opened.is_some()),
            screen,
            chunks,
            answer,
            answered: None,
            _work: cancel.clone().drop_guard(),
        };
        let instruction = instruction.to_owned();
        tokio::spawn(async move {
            let look = look(&shared, &instruction, opened);
            let Some(Some((frame, ran))) = cancel.run_until_cancelled(look).await else { return };
            if cancel.is_cancelled() || asked.fetch_add(1, Ordering::Relaxed) >= shared.config.max_questions_ahead {
                return;
            }
            let task = shared.expected_task(&instruction);
            let left = shared.to_go_on_with(&task, &instruction);
            let acted_on = ran.as_ref().map(|ran| ran.on.clone());
            let context = Asked {
                turn_id: new_id(),
                task: &task,
                instruction: &instruction,
                taught: None,
                left: left.as_ref(),
                history: shared.history_with(&task, &instruction),
                last_action_ms: ran.as_ref().map(|ran| ran.ended_ms),
                step_index: usize::from(ran.is_some()),
                outcomes: ran.into_iter().map(|ran| ran.performed.outcome).collect(),
                max_steps: shared.config.max_steps,
                display_changed: false,
                needs_picture: false,
                acted_on: acted_on.as_ref(),
            };
            let context = shared.context(context, &frame);
            let provider = {
                let mut state = shared.state();
                state.observer.pause(shared.config.observation.speech_pause);
                state.has_unused_answer = true;
                state.provider.clone()
            };
            let _ = show.send(frame);
            let hold = |chunk| {
                let _ = write.send(chunk);
            };
            // It stops the model in its own way when it is cancelled.
            let _ = reply.send(provider.decide(&context, &hold, &cancel).await);
        });
        question
    }

    /// The screen that the answer is about, if it is `now` as good as asking again in this `round`.
    pub(super) async fn screen(&mut self, round: usize, now: &ScreenFrame, shared: &Shared) -> Option<ScreenFrame> {
        if round != self.round {
            return None;
        }
        let seen = (&mut self.screen).await.ok()?;
        self.answered = self.answer.try_recv().ok();
        if matches!(self.answered, Some(Err(_))) {
            // What was wrong then may be over.
            return None;
        }
        let age_ms = monotonic_ms() - seen.monotonic_ms;
        // The model may need a while yet, and then its actions need a screen that is not too old.
        let is_young = age_ms <= millis(shared.config.max_frame_age);
        (is_young && difference(&seen, now, age_ms, false, &shared.config).is_none()).then_some(seen)
    }

    /// Hands on what was held back, and then the rest as it comes.
    pub(super) async fn answer(mut self, on_chunk: ChunkHandler<'_>) -> Result<ModelDecision, ProviderError> {
        while let Some(chunk) = self.chunks.recv().await {
            on_chunk(chunk);
        }
        match self.answered {
            Some(answer) => answer,
            None => self.answer.await.unwrap_or(Err(ProviderError::Cancelled)),
        }
    }
}

/// The screen for a question, and what was opened before it. `None` if the model is not to be asked: the
/// screen is private, or the instruction needs no model.
async fn look(
    shared: &Shared,
    instruction: &str,
    result: Option<watch::Receiver<Option<Opened>>>,
) -> Option<(ScreenFrame, Option<Ran>)> {
    let (frame, ran) = match result {
        Some(mut result) => {
            let ran = opened(&mut result).await?.ran;
            let passed = Duration::from_secs_f64((monotonic_ms() - ran.ended_ms).max(0.0) / 1_000.0);
            tokio::time::sleep(shared.config.settle.saturating_sub(passed)).await;
            (shared.screen.fresh_frame().await.ok()?, Some(ran))
        }
        None => {
            let frame = shared.current_frame().await.ok()?;
            let (last_scroll, last_step) = shared.what_was_last();
            let routines = shared.routines(&[]);
            let desktop = &*shared.desktop;
            let direct =
                direct::decide(instruction, 0, &frame, desktop, &routines, last_scroll.as_ref(), last_step.as_ref()).await;
            if direct.is_some() {
                return None;
            }
            (frame, None)
        }
    };
    (!frame.jpeg.is_empty() && !is_private(&frame)).then_some((frame, ran))
}
