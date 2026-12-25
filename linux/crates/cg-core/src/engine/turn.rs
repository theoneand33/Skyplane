//! One turn: the rounds of looking, deciding and acting that carry out one instruction.

mod replay;

pub(super) use replay::Taught;

use super::ahead::{HeadStart, Question};
use super::context::{Asked, HISTORY_IN_CONTEXT};
use super::early::{Early, Ran, only_typed};
use super::fence::{is_unchanged, millis};
use super::follow::{Next, Trail};
use super::hand::{Cancelled, Hand};
use super::join;
use super::perform::{Check, Lead, Performed, needs_same_screen};
use super::progress::shorten;
use super::proof;
use super::repeats::{Fingerprint, Repeats};
use super::scrolling::{LastScroll, is_short, measured, told};
use super::{CAPTURE_ERROR, MODEL_ERROR, STEP_LIMIT_REPLY, STILL_WAITING_REPLY, Shared, TurnEnd, TurnResult, undo};
use crate::clock::monotonic_ms;
use crate::controls::Control;
use crate::key_chord::Modifier;
use crate::memory::{MemoryScope, TaskRecord, TaskState, Unfinished};
use crate::models::{
    ActionOutcome, AssistantState, ConfirmationSubject, DesktopAction, DesktopActionKind as Kind, ModelDecision,
    PendingConfirmation, Rect2D, ScreenAnnotation, ScreenFrame, TurnContext, TurnEvent, new_id,
};
use crate::movement::Movement;
use crate::ports::{DecisionChunk, ProviderError};
use crate::safety::RiskTier;
use crate::trace::{self, Stage};
use crate::vocabulary;
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

const UNVERIFIED_REPLY: &str = "Could not verify the task in this turn.";
const NOT_UNDERSTOOD: &str = "An action of your answer could not be understood. Neither it nor anything after it was done.";
const NOTHING_MOVED_REPLY: &str = "Nothing moved. This may be the end of it.";
const EXPIRED_REPLY: &str = "Screen capture expired before acting.";
/// Rounds in a row that only look at an unchanged screen.
const MAX_EMPTY_STEPS: usize = 2;
/// Rounds in which the model asked for something already done.
const MAX_DUPLICATE_STEPS: usize = 2;
/// How many small steps make one of another model.
const SMALL_STEPS: usize = 4;
/// Waits the executor honours, in milliseconds.
const MIN_WAIT_MS: i64 = 10;
const MAX_WAIT_MS: i64 = 5_000;
const DEFAULT_WAIT_MS: i64 = 250;
/// A picture this soon after an action may not show yet what the action did.
const EFFECT_MS: f64 = 2_000.0;
/// How long a view that has not moved yet may still take.
const LATE_SCROLL: Duration = Duration::from_millis(300);

pub(super) struct Turn {
    hand: Hand,
    /// What began before the user had finished, until the round comes that it belongs to.
    begun: HeadStart,
    /// Set for a step of a routine.
    taught: Option<Taught>,
    id: String,
    task: TaskRecord,
    /// What the user wants to go on with, as it was before this turn.
    left: Option<Unfinished>,
    /// Whether it is written down how far this turn gets.
    is_recorded: bool,
    outcomes: Vec<ActionOutcome>,
    /// The last thing the assistant said.
    reply: String,
    /// What the last decision was about, in a few words.
    status: String,
    /// Rounds so far, and how many of them counted against `allowed_steps`.
    rounds: usize,
    steps: usize,
    /// `steps_at_once`, and as many again each time the user allows it.
    allowed_steps: usize,
    /// How many steps the turn may take before it asks the user.
    steps_at_once: usize,
    /// See [`ProviderCapabilities::takes_small_steps`](crate::capabilities::ProviderCapabilities::takes_small_steps).
    takes_small_steps: bool,
    decisions: usize,
    display_bounds: Option<Rect2D>,
    /// When the last action ended. Waiting is none.
    last_action_ms: Option<f64>,
    /// When the last action ended, whatever came of it.
    ended_ms: f64,
    /// The screen after the last action, which the next round starts from.
    result: Option<ScreenFrame>,
    /// The control this round's click was matched to by its label, without the model.
    target: Option<Control>,
    /// This round's decision is not the model's.
    is_direct: bool,
    /// The model said that it cannot do without.
    needs_picture: bool,
    /// The screen that the last action was done on.
    acted_on: Option<ScreenFrame>,
    /// The last scroll of this round, and the screen before it.
    scrolled: Option<(DesktopAction, ScreenFrame)>,
    repeats: Repeats,
    typed: Option<Beginning>,
    duplicate_steps: usize,
    empty_steps: usize,
    last_empty_frame: Option<ScreenFrame>,
    /// Time spent in rounds that only waited.
    waited_ms: f64,
    wait_spent: bool,
}

/// Why a turn ended without success.
enum Stop {
    Cancelled,
    /// Neither the instruction nor the screen is at fault; shown as an error.
    Error(String),
    /// The same, but a part of the answer may have been good.
    Unreadable(String),
    Failed(String),
    /// The user or the safety rules said no, so there is nothing to go on with later.
    Refused(String),
}

type Step<T> = Result<T, Stop>;

impl From<Cancelled> for Stop {
    fn from(_: Cancelled) -> Self {
        Self::Cancelled
    }
}

fn failed<T>(reply: impl Into<String>) -> Step<T> {
    Err(Stop::Failed(reply.into()))
}

/// What an action rests on.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Footing {
    /// The screen that the model saw.
    Seen,
    /// The one before was a stroke of the same drawing.
    Drawing,
    /// The one before left behind what this one needs, which was checked just now.
    Joined,
}

/// How a round ended.
#[derive(PartialEq)]
enum Round {
    Done,
    /// Counts against the step limit.
    Step,
    /// Only waited, which has its own limit.
    Waited,
}

impl Turn {
    pub(super) fn new(shared: Arc<Shared>, cancel: CancellationToken, instruction: &str, begun: HeadStart) -> Self {
        let task = shared.task_for(instruction);
        shared.remember(shared.memory.append_history(task.id, "user", instruction));
        let left = shared.to_go_on_with(&task, instruction);
        let is_undoing = undo::is_asked_for(instruction);
        // What was cut off before can still be gone on with after that.
        let progress = if is_undoing { None } else { shared.progress(&task, instruction, left.as_ref()) };
        let is_recorded = progress.is_some();
        {
            let mut state = shared.state();
            if cancel.is_cancelled() {
                // The interruption came before there was anything to take, and another turn may have its own.
                shared.cut_off(progress, "Interrupted");
            } else {
                state.progress = progress;
            }
        }
        let has_acted = Arc::default();
        let instruction = instruction.to_owned();
        let hand = Hand { shared, cancel, instruction, is_undoing, started_ms: monotonic_ms(), has_acted };
        Self { left, is_recorded, ..Self::with(hand, task, begun, None) }
    }

    fn with(hand: Hand, task: TaskRecord, begun: HeadStart, taught: Option<Taught>) -> Self {
        let takes_small_steps = hand.shared.state().provider.capabilities().takes_small_steps;
        let steps_at_once = hand.shared.config.max_steps * if takes_small_steps { SMALL_STEPS } else { 1 };
        Self {
            hand,
            begun,
            taught,
            id: new_id(),
            task,
            left: None,
            is_recorded: false,
            outcomes: Vec::new(),
            reply: String::new(),
            status: String::new(),
            rounds: 0,
            steps: 0,
            allowed_steps: steps_at_once,
            steps_at_once,
            takes_small_steps,
            decisions: 0,
            display_bounds: None,
            last_action_ms: None,
            ended_ms: 0.0,
            result: None,
            target: None,
            is_direct: false,
            needs_picture: false,
            acted_on: None,
            scrolled: None,
            repeats: Repeats::default(),
            typed: None,
            duplicate_steps: 0,
            empty_steps: 0,
            last_empty_frame: None,
            waited_ms: 0.0,
            wait_spent: false,
        }
    }

    pub(super) async fn run(mut self) -> TurnResult {
        trace::mark(Stage::TurnStarted);
        let end = self.rounds().await;
        trace::mark(Stage::TurnEnded);
        let is_refused = matches!(end, Err(Stop::Refused(_)));
        if is_refused {
            // Before anything can interrupt the rest, which would keep it.
            let _ = self.hand.with_state(|state| self.hand.shared.settle(state.progress.take()));
        }
        if end.is_err() && !self.hand.cancel.is_cancelled() {
            // After an interruption this is up to `interrupt`: another turn may hold keys by now.
            self.hand.shared.desktop.release_all_held_inputs().await;
        }
        let mut state = self.hand.shared.state();
        let mut idle = AssistantState::Idle;
        let (end, reply) = match end {
            _ if self.hand.cancel.is_cancelled() => (TurnEnd::Cancelled, "Cancelled".to_owned()),
            Err(Stop::Cancelled) => (TurnEnd::Cancelled, "Cancelled".to_owned()),
            Err(Stop::Error(message) | Stop::Unreadable(message)) => {
                idle = AssistantState::Error(message.clone());
                (TurnEnd::Failed, message)
            }
            Err(Stop::Failed(reply) | Stop::Refused(reply)) => (TurnEnd::Failed, reply),
            Ok(()) => (TurnEnd::Succeeded, self.reply),
        };
        // After an interruption the progress was taken by `interrupt`, and another turn may have its own by now.
        let progress = if self.hand.cancel.is_cancelled() { None } else { state.progress.take() };
        let can_continue = match end {
            _ if is_refused => false,
            TurnEnd::Cancelled if self.hand.cancel.is_cancelled() => self.is_recorded,
            TurnEnd::Succeeded => {
                self.hand.shared.settle(progress);
                false
            }
            TurnEnd::Failed | TurnEnd::Cancelled => self.hand.shared.cut_off(progress, &reply),
        };
        match end {
            TurnEnd::Succeeded => {
                state.samples.succeeded += 1;
                // The task is not over while something from before this instruction is still left.
                let left = self.hand.shared.remember(self.hand.shared.memory.unfinished(self.task.id)).flatten();
                let now = if left.is_some() { TaskState::Interrupted } else { TaskState::Completed };
                self.hand.shared.update_task(self.task.id, now, Some(&reply));
            }
            TurnEnd::Failed => self.hand.shared.update_task(self.task.id, TaskState::Active, Some(&reply)),
            TurnEnd::Cancelled => state.samples.cancelled += 1,
        }
        if !self.hand.cancel.is_cancelled() {
            state.turn = None;
            state.set_assistant(idle);
        }
        drop(state);
        TurnResult {
            turn_id: self.id,
            task_id: self.task.id,
            end,
            reply,
            outcomes: self.outcomes,
            steps: self.decisions,
            can_continue,
            can_retry: end == TurnEnd::Failed && !is_refused,
        }
    }

    async fn rounds(&mut self) -> Step<()> {
        loop {
            if self.steps >= self.allowed_steps {
                self.ask_for_more_steps().await?;
            }
            let started = monotonic_ms();
            match self.round(started).await? {
                Round::Done => {
                    if self.hand.is_undoing {
                        self.hand.with_state(|state| state.steps.take_back())?;
                    }
                    return Ok(());
                }
                Round::Step => self.steps += 1,
                Round::Waited => self.waited_ms += monotonic_ms() - started,
            }
            self.rounds += 1;
        }
    }

    /// Goes on with this turn if the user allows it. After a "no" the task can still be continued later.
    async fn ask_for_more_steps(&mut self) -> Step<()> {
        let count = self.steps_at_once;
        let used = format!("The task is not finished after {} steps.", self.steps);
        let reason = if self.status.is_empty() { used } else { format!("{used} Last step: {}", self.status) };
        if !self.confirm(ConfirmationSubject::MoreSteps { count, reason }).await? {
            return failed(STEP_LIMIT_REPLY);
        }
        self.allowed_steps += count;
        // As after a "continue", nothing from before counts against the new steps.
        self.repeats = Repeats::default();
        (self.duplicate_steps, self.empty_steps, self.last_empty_frame) = (0, 0, None);
        (self.waited_ms, self.wait_spent) = (0.0, false);
        // The answer may have taken long, so the next round looks anew.
        self.result = None;
        Ok(())
    }

    async fn round(&mut self, started_ms: f64) -> Step<Round> {
        let label = match &self.taught {
            Some(taught) => taught.place(),
            None => if self.rounds == 0 { "Observing" } else { "Checking" }.into(),
        };
        self.show(AssistantState::Thinking { label })?;
        let now = self.observe().await?;
        let early = Early::new(&self.hand);
        if let Some((decision, ran)) = self.opened().await? {
            self.present(&decision, 0.0, &now, &early)?;
            self.hand.announce(&ran.action, &ran.on, &decision.status_label)?;
            let acted = self.act(&decision, &now, [ran].into(), Vec::new(), None).await?;
            return self.conclude(&decision, acted, None).await;
        }
        let (frame, question) = self.asked(now).await?;
        let decided = self.decide(&frame, &early, question).await;
        let is_waiting = |decision: &ModelDecision| {
            let planned = || decision.actions.iter().take_while(|a| a.kind != Kind::Finish);
            planned().next().is_some() && planned().all(|a| a.kind == Kind::Wait)
        };
        let (decision, ran, drawn) = match decided {
            Ok((decision, latency_ms)) => {
                if is_waiting(&decision) && (self.wait_spent || self.wait_left_ms(started_ms) < MIN_WAIT_MS as f64) {
                    return failed(STILL_WAITING_REPLY);
                }
                self.present(&decision, latency_ms, decision.seen.as_deref().unwrap_or(&frame), &early)?;
                let (ran, drawn) = early.finish().await;
                (decision, ran, drawn)
            }
            Err(Stop::Unreadable(message)) => {
                let (ran, drawn) = early.finish().await;
                if ran.is_empty() {
                    return Err(Stop::Error(message));
                }
                // The beginning of the answer was good and has been acted on, so the model hears about that.
                // A text that broke off is no action of it.
                let whole = ran.iter().filter(|ran| ran.part.is_none());
                let actions = whole.map(|ran| ran.action.clone()).collect();
                (ModelDecision { actions, is_cut: true, ..ModelDecision::default() }, ran, drawn)
            }
            Err(stop) => return Err(stop),
        };
        // A model that went on looking means the places of what it saw last, so everything is judged and checked on that.
        let frame = decision.seen.as_deref().cloned().unwrap_or(frame);
        let (decision, waiting) = (&decision, is_waiting(&decision));

        if ran.is_empty() && decision.is_cut && decision.actions.is_empty() {
            self.not_understood();
            self.empty_steps += 1;
            return if self.empty_steps >= MAX_EMPTY_STEPS { failed(UNVERIFIED_REPLY) } else { Ok(Round::Step) };
        }
        if ran.is_empty() && decision.actions.iter().all(|a| a.kind == Kind::Finish) {
            return self.nothing_to_do(decision, &frame, started_ms).await;
        }
        let waiting_since = waiting.then_some(started_ms);
        let acted = self.act(decision, &frame, ran.into(), drawn, waiting_since).await?;
        self.conclude(decision, acted, waiting_since).await
    }

    /// Looks at what the round's actions did, and tells how it ended.
    async fn conclude(&mut self, decision: &ModelDecision, acted: Acted, waiting_since: Option<f64>) -> Step<Round> {
        self.hand.live()?;
        let goal = proof::Goal { steps: &acted.steps, shows: decision.shows.as_deref() };
        // An answer that broke off between two actions did so on a new look.
        if acted.used_desktop && self.result.is_none() {
            // Without an end that anybody has to see there is nothing to wait for.
            let is_last = acted.complete && decision.done && self.scrolled.is_none();
            let shared = self.hand.shared.clone();
            let mut watch = proof::Watch::new(goal, &shared.config);
            let limit = if is_last && decision.needs_verification { watch.limit() } else { shared.config.settle };
            let mut has_answered = |now: &ScreenFrame| !decision.needs_verification || watch.is_over(now);
            self.verify(waiting_since, limit, is_last.then_some(&mut has_answered)).await?;
        }
        let is_stuck = self.measure_scroll().await?;
        // Other steps may have worked, so then the model looks.
        if is_stuck && self.is_direct && decision.actions.len() == 1 {
            return failed(NOTHING_MOVED_REPLY);
        }
        let round = if waiting_since.is_some() { Round::Waited } else { Round::Step };
        if acted.duplicate {
            self.duplicate_steps += 1;
            if self.duplicate_steps >= MAX_DUPLICATE_STEPS {
                return failed(UNVERIFIED_REPLY);
            }
            return Ok(round);
        }
        if acted.did_something {
            self.empty_steps = 0;
            self.last_empty_frame = None;
        }
        let is_shown = || {
            self.result.as_ref().is_some_and(|now| {
                goal.is_reached(now) || self.hand.is_undoing && self.hand.shared.shows_undone(&acted.steps, now)
            })
        };
        let is_done = acted.complete && decision.done && !is_stuck && (!decision.needs_verification || is_shown());
        Ok(if is_done { Round::Done } else { round })
    }

    // Looking and deciding

    async fn observe(&mut self) -> Step<ScreenFrame> {
        if let Some(result) = self.result.take() {
            return Ok(result);
        }
        let shared = &self.hand.shared;
        let frame = if self.rounds == 0 { shared.current_frame().await } else { shared.screen.fresh_frame().await };
        self.hand.live()?;
        frame.map_err(|error| Stop::Error(format!("{CAPTURE_ERROR}{error}")))
    }

    /// What this instruction opened before the user had finished it, once that is over.
    async fn opened(&mut self) -> Step<Option<(ModelDecision, Ran)>> {
        let Some((opening, decision)) = self.begun.opening.take() else { return Ok(None) };
        self.show(AssistantState::Thinking { label: decision.status_label.clone() })?;
        let ran = self.hand.cancel.run_until_cancelled(opening.ran()).await.flatten();
        self.hand.live()?;
        Ok(ran.map(|ran| (decision, ran)))
    }

    /// The screen that this round rests on, with the question about it if the model has that already.
    async fn asked(&mut self, now: ScreenFrame) -> Step<(ScreenFrame, Option<Question>)> {
        let Some(mut question) = self.begun.question.take() else { return Ok((now, None)) };
        let seen = question.screen(self.rounds, &now, &self.hand.shared);
        let seen = self.hand.cancel.run_until_cancelled(seen).await.flatten();
        self.hand.live()?;
        Ok(match seen {
            Some(seen) => (seen, Some(question)),
            None => (now, None),
        })
    }

    async fn decide(&mut self, frame: &ScreenFrame, early: &Early, question: Option<Question>) -> Step<(ModelDecision, f64)> {
        let desktop = &*self.hand.shared.desktop;
        let (last_scroll, last_step) = self.hand.shared.what_was_last();
        let direct = match self.taught {
            // Whoever taught it saw that the screen was right for it. Now the model has to.
            Some(_) => None,
            None => {
                let routines = self.routines();
                let (last_scroll, last_step) = (last_scroll.as_ref(), last_step.as_ref());
                let instruction = &self.hand.instruction;
                super::direct::decide(instruction, self.rounds, frame, desktop, &routines, last_scroll, last_step).await
            }
        };
        self.hand.live()?;
        self.is_direct = direct.is_some();
        // Anything else in between, and "more" or "keep going" no longer mean the scroll before it.
        let only = direct.as_ref().and_then(|direct| match &direct.decision.actions[..] {
            [only] => Some(only),
            _ => None,
        });
        let scroll = only.and_then(|only| LastScroll::of(only, frame));
        let shared = &self.hand.shared;
        if scroll.is_some() {
            // It must not take the place of a task that was cut off, whether it is stopped or finds nothing to scroll.
            self.hand.with_state(|state| shared.forget(state.progress.take(), self.left.as_ref()))?;
            self.is_recorded = false;
        }
        shared.state().last_scroll = scroll;
        self.target = direct.as_ref().and_then(|direct| direct.target.clone());
        if let Some(direct) = direct {
            return Ok((direct.decision, 0.0));
        }
        let display_changed =
            self.display_bounds.replace(frame.display.bounds).is_some_and(|bounds| bounds != frame.display.bounds);
        let started = monotonic_ms();
        let mut result = if let Some(question) = question {
            let on_chunk = |chunk| self.receive(chunk, frame, early);
            self.hand.shared.state().has_unused_answer = false;
            let answer = question.answer(&on_chunk);
            self.hand.cancel.run_until_cancelled(answer).await.unwrap_or(Err(ProviderError::Cancelled))
        } else {
            self.ask(frame, early, display_changed).await
        };
        if let Ok(ModelDecision { needs_picture: true, usage, .. }) = &result
            && !std::mem::replace(&mut self.needs_picture, true)
        {
            self.hand.live()?;
            self.hand.shared.state().count_usage(*usage);
            result = self.ask(frame, early, display_changed).await;
        }
        self.hand.live()?;
        match result {
            Ok(decision) => {
                self.hand.shared.state().count_usage(decision.usage);
                Ok((decision, monotonic_ms() - started))
            }
            Err(ProviderError::Cancelled) => Err(Stop::Cancelled),
            Err(ProviderError::UserFacing(message)) => Err(Stop::Error(message)),
            Err(ProviderError::Other(message)) => Err(Stop::Unreadable(format!("{MODEL_ERROR}{message}"))),
        }
    }

    async fn ask(&self, frame: &ScreenFrame, early: &Early, display_changed: bool) -> Result<ModelDecision, ProviderError> {
        let context = self.context(frame, display_changed);
        let provider = self.hand.shared.state().provider.clone();
        provider.decide(&context, &|chunk| self.receive(chunk, frame, early), &self.hand.cancel).await
    }

    /// What the user asked for, now or when they taught this step.
    fn instruction(&self) -> &str {
        self.taught.as_ref().map_or(&self.hand.instruction, |taught| &taught.instruction)
    }

    fn context(&self, frame: &ScreenFrame, display_changed: bool) -> TurnContext {
        let shared = &self.hand.shared;
        let asked = Asked {
            turn_id: self.id.clone(),
            task: &self.task,
            instruction: self.instruction(),
            taught: self.taught.as_ref(),
            left: self.left.as_ref(),
            history: shared.remember(shared.memory.recent_history(self.task.id, HISTORY_IN_CONTEXT)).unwrap_or_default(),
            outcomes: self.outcomes.clone(),
            last_action_ms: self.last_action_ms,
            step_index: self.rounds,
            max_steps: self.allowed_steps + (self.rounds - self.steps),
            display_changed,
            needs_picture: self.needs_picture,
            acted_on: self.acted_on.as_ref(),
        };
        shared.context(asked, frame)
    }

    /// Takes a finished part of a decision that is still being written.
    fn receive(&self, chunk: DecisionChunk, frame: &ScreenFrame, early: &Early) {
        let mut slot = early.lock();
        match chunk {
            DecisionChunk::StatusLabel(label) if !slot.has_begun() && !label.is_empty() => {
                let _ = self.show(AssistantState::Thinking { label });
            }
            DecisionChunk::StatusLabel(_) => {}
            DecisionChunk::Annotation(annotation) => {
                slot.annotations.push(annotation);
                let _ = self.emit(drawing(&slot.annotations, frame));
            }
            // The beginning of a text is there already, which only the whole action can go on with.
            _ if self.typed.is_some() => {}
            part => {
                drop(slot);
                early.receive(part, frame, &self.repeats);
            }
        }
    }

    /// Shows, says and remembers what the decision holds besides actions.
    fn present(&mut self, decision: &ModelDecision, latency_ms: f64, frame: &ScreenFrame, early: &Early) -> Step<()> {
        self.emit(TurnEvent::ModelDecision { decision: decision.clone(), latency_ms })?;
        self.decisions += 1;
        self.status.clone_from(&decision.status_label);
        let memory = &self.hand.shared.memory;
        if let Some(title) = decision.task_title.as_deref().filter(|title| !title.is_empty()) {
            self.hand.shared.remember(memory.update_task(self.task.id, Some(title), None, None));
            if let Some(task) = self.hand.shared.state().task.as_mut().filter(|task| task.id == self.task.id) {
                task.title = title.to_owned();
            }
        }
        for update in &decision.memory_updates {
            let scope = match update.scope.to_lowercase().as_str() {
                "vocabulary" => {
                    // One that cannot be a word is of no use.
                    let _ = vocabulary::pick_up(memory, &update.value);
                    continue;
                }
                "preference" | "preferences" => MemoryScope::Preference,
                "global" | "permanent" => MemoryScope::Global,
                _ => MemoryScope::Task(self.task.id),
            };
            self.hand.shared.remember(memory.upsert_note(scope, &update.key, &update.value));
        }
        {
            // Drawings already shown keep their ids, so the overlay adds the rest to them.
            let mut slot = early.lock();
            let shown = slot.annotations.len();
            if shown < decision.annotations.len() {
                slot.annotations.extend_from_slice(&decision.annotations[shown..]);
                self.emit(drawing(&slot.annotations, frame))?;
            }
        }
        if !decision.spoken_reply.is_empty() {
            self.reply.clone_from(&decision.spoken_reply);
            self.hand.shared.remember(memory.append_history(self.task.id, "assistant", &self.reply));
            trace::mark(Stage::ReplyShown);
            self.emit(TurnEvent::SpokenOutput(self.reply.clone()))?;
        }
        Ok(())
    }

    /// A decision without actions: an answer, a drawing, or a request to look again.
    async fn nothing_to_do(&mut self, decision: &ModelDecision, frame: &ScreenFrame, started_ms: f64) -> Step<Round> {
        // A drawing can also explain why something cannot be undone.
        let is_answer = !decision.annotations.is_empty() && !self.hand.is_undoing;
        if (decision.done && !decision.needs_verification) || is_answer {
            return Ok(Round::Done);
        }
        let reply_or =
            |fallback: &str| if decision.spoken_reply.is_empty() { fallback.to_owned() } else { decision.spoken_reply.clone() };
        if !decision.needs_verification {
            return failed(reply_or(UNVERIFIED_REPLY));
        }
        let config = &self.hand.shared.config;
        // Something moves on screen, such as a progress bar: watching it is waiting.
        let progress =
            self.last_empty_frame.replace(frame.clone()).is_some_and(|last| !is_unchanged(frame, &last, config.max_hash_delta));
        if progress {
            if self.wait_spent || self.wait_left_ms(started_ms) <= 0.0 {
                return failed(STILL_WAITING_REPLY);
            }
            self.empty_steps = 0;
        }
        self.empty_steps += 1;
        if self.empty_steps >= MAX_EMPTY_STEPS {
            return failed(reply_or(UNVERIFIED_REPLY));
        }
        let pause =
            if progress { config.settle.max(config.progress_poll).min(self.wait_left(started_ms)) } else { config.settle };
        self.show(AssistantState::Verifying)?;
        self.hand.sleep(pause).await?;
        Ok(if progress { Round::Waited } else { Round::Step })
    }

    // Acting

    /// Runs the decision's actions until one fails, changes what the next ones rely on, or the
    /// screen is no longer the one the model saw. `waiting_since` is set in a round that only waits.
    async fn act(
        &mut self,
        decision: &ModelDecision,
        frame: &ScreenFrame,
        mut ran: VecDeque<Ran>,
        mut drawn: Vec<ScreenAnnotation>,
        waiting_since: Option<f64>,
    ) -> Step<Acted> {
        let mut acted = Acted::default();
        let mut last_kind = None;
        // The screen that the next action is judged on. For one that follows on another it is a new one.
        let (seen, mut frame) = (frame, frame.clone());
        let mut footing = Footing::Seen;
        let is_told = self.is_direct;
        // The next action, once a name in it has become a place.
        let mut found: Option<DesktopAction> = None;
        for (index, action) in decision.actions.iter().enumerate() {
            self.hand.live()?;
            if action.kind == Kind::Finish {
                break;
            }
            let mut action = found.take().unwrap_or_else(|| action.clone());
            if let Some(text) = action.text.as_mut().filter(|text| text.contains("\r\n")) {
                *text = text.replace("\r\n", "\n");
            }
            if let (Kind::Wait, Some(since)) = (action.kind, waiting_since) {
                if self.awaits_effect(seen) {
                    // The application went on while the model was thinking about the picture.
                    let passed_ms = (monotonic_ms() - seen.monotonic_ms) as i64;
                    let left_ms = action.duration_ms.unwrap_or(DEFAULT_WAIT_MS).clamp(MIN_WAIT_MS, MAX_WAIT_MS) - passed_ms;
                    if left_ms <= 0 {
                        self.outcomes.push(ActionOutcome::success(&action, "Waited while you were thinking"));
                        acted.did_something = true;
                        continue;
                    }
                    action.duration_ms = Some(left_ms);
                }
                let left_ms = self.wait_left_ms(since);
                if self.wait_spent || left_ms < MIN_WAIT_MS as f64 {
                    self.wait_spent = true;
                    return Ok(acted);
                }
                if action.duration_ms.unwrap_or(DEFAULT_WAIT_MS).clamp(MIN_WAIT_MS, MAX_WAIT_MS) as f64 >= left_ms {
                    action.duration_ms = Some(left_ms as i64);
                    self.wait_spent = true;
                }
            }
            let begun = ran.pop_front();
            if action.named.is_some() && action.start().is_none() {
                if let Some(ran) = &begun {
                    action = ran.action.clone();
                } else {
                    match self.hand.follow(Trail { seen, last: None, since_ms: monotonic_ms(), is_told }, &action).await? {
                        Next::Ready(ready) => (frame, action) = *ready,
                        Next::Unclear(reason, now) => {
                            self.outcomes.push(ActionOutcome::stale(&action, reason));
                            self.result = now;
                            return Ok(acted);
                        }
                    }
                }
            }
            let mut done_early = None;
            if let Some(Ran { on, performed, part, ended_ms, .. }) = begun {
                frame = on;
                match part {
                    Some(part) if performed.outcome.skipped_due_to_stale_frame => {
                        self.typed = Some(Beginning { text: part, on: frame.clone(), has_moved: false });
                        // The text is on the screen, whatever becomes of the rest.
                        self.last_action_ms = Some(ended_ms);
                        (acted.did_something, acted.used_desktop) = (true, true);
                        // The whole text is an action of its own.
                        self.hand.with_state(|state| {
                            self.hand.shared.step_ends(&mut state.progress, &performed.outcome);
                        })?;
                        match self.look_at_typed(&action).await? {
                            Some(now) => (frame, footing) = (now, Footing::Joined),
                            None => done_early = Some((performed, ended_ms)),
                        }
                    }
                    _ => done_early = Some((performed, ended_ms)),
                }
            }
            let fingerprint = Fingerprint::new(&action, &frame, &self.hand.shared.safety.home);
            let (performed, ended_ms) = match done_early {
                Some(done) => done,
                None => {
                    // An answer that presses a key several times means that.
                    let is_pressed_again = || {
                        let key = join::chord(&action);
                        key.is_some() && acted.steps.iter().any(|step| join::chord(&step.action) == key)
                    };
                    let is_meant = self.takes_small_steps || is_pressed_again();
                    if (!is_meant || join::activates(&action))
                        && let Some(objection) =
                            self.repeats.objection(&action, &fingerprint, &frame, self.hand.shared.config.max_hash_delta)
                    {
                        self.outcomes.push(ActionOutcome::failure(&action, objection));
                        acted.duplicate = true;
                        return Ok(acted);
                    }
                    if action.kind == Kind::RunRoutine {
                        let outcome = self.run_routine(&action, &frame, &decision.status_label).await?;
                        let is_done = outcome.succeeded;
                        self.record_outcome(outcome)?;
                        if !is_done {
                            return Ok(acted);
                        }
                        self.repeats.record(&action, fingerprint, &frame);
                        self.hand.shared.state().observer.screen_changed();
                        (acted.did_something, acted.used_desktop) = (true, true);
                        if self.defer_rest(&action, &decision.actions[index + 1..], None) {
                            return Ok(acted);
                        }
                        continue;
                    }
                    if action.kind == Kind::Watch {
                        let outcome = self.watch(&action, &frame, &decision.status_label)?;
                        let is_watching = outcome.succeeded;
                        self.record_outcome(outcome)?;
                        if !is_watching {
                            return Ok(acted);
                        }
                        self.repeats.record(&action, fingerprint, &frame);
                        acted.did_something = true;
                        continue;
                    }
                    if let Some(outcome) = self.draw(&action, &mut drawn, &frame)? {
                        self.outcomes.push(outcome);
                        self.repeats.record(&action, fingerprint, &frame);
                        acted.did_something = true;
                        continue;
                    }
                    if action.kind == Kind::DrawPath && last_kind == Some(Kind::DrawPath) {
                        footing = Footing::Drawing;
                    }
                    let typed = match self.typed.as_ref().map_or(Ok(""), |typed| typed.of(&action, &frame)) {
                        Ok(typed) => typed.to_owned(),
                        Err(detail) => {
                            self.outcomes.push(ActionOutcome::stale(&action, detail));
                            return Ok(acted);
                        }
                    };
                    let performed = self.dispatch(&action, &typed, &frame, &decision.status_label, footing).await?;
                    if !performed.outcome.skipped_due_to_stale_frame {
                        self.typed = self.typed.take().and_then(|before| before.after(&action, &frame, &typed));
                    }
                    (performed, monotonic_ms())
                }
            };
            self.ended_ms = ended_ms;
            self.hand.live()?;
            let begun_as = performed.outcome.action_id.clone();
            if !self.accept(performed)? {
                return Ok(acted);
            }
            self.hand.with_state(|state| state.steps.end(&begun_as, &action))?;
            if action.kind == Kind::Scroll {
                self.scrolled = Some((action.clone(), frame.clone()));
            }
            self.repeats.record(&action, fingerprint, &frame);
            self.hand.shared.state().observer.screen_changed();
            acted.did_something = true;
            acted.used_desktop = true;
            if action.kind != Kind::Wait {
                self.last_action_ms = Some(ended_ms);
            }
            last_kind = Some(action.kind);
            let tier = self.hand.judge(&action, &frame).tier;
            self.acted_on = Some(frame.clone());
            acted.steps.push(proof::Step { action: action.clone(), on: frame.clone(), tier });
            let rest = &decision.actions[index + 1..];
            if !ran.is_empty() {
                continue;
            }
            if rest.first().is_some_and(|next| is_told || join::can_follow(&action, next)) {
                let step = join::Step { action: &action, on: &frame };
                match self.hand.follow(Trail { seen, last: Some(step), since_ms: ended_ms, is_told }, &rest[0]).await? {
                    Next::Ready(ready) => {
                        let (now, next) = *ready;
                        (frame, found, footing) = (now, Some(next), Footing::Joined);
                    }
                    Next::Unclear(reason, now) => {
                        self.defer_rest(&action, rest, Some(&reason));
                        self.result = now;
                        return Ok(acted);
                    }
                }
            } else if self.defer_rest(&action, rest, None) {
                return Ok(acted);
            } else {
                footing = Footing::Seen;
            }
        }
        if let Some(Ran { on, performed, part, ended_ms, .. }) = ran.pop_front() {
            self.ended_ms = ended_ms;
            // The finished answer does not hold it, but it was done.
            self.typed = part.map(|text| Beginning { text, on, has_moved: false });
            self.last_action_ms = Some(ended_ms);
            self.accept(performed)?;
            (acted.did_something, acted.used_desktop) = (true, true);
            return Ok(acted);
        }
        if decision.is_cut {
            self.not_understood();
            return Ok(acted);
        }
        // A wait cut short by the budget proves nothing about what it waited for.
        acted.complete = !(waiting_since.is_some() && self.wait_spent);
        Ok(acted)
    }

    /// Begins to watch for something. It goes on after this turn, whatever becomes of that.
    fn watch(&self, action: &DesktopAction, frame: &ScreenFrame, status: &str) -> Step<ActionOutcome> {
        self.hand.announce(action, frame, status)?;
        Ok(self.hand.shared.watch(action, self.instruction(), frame))
    }

    /// Handles the actions that only change the overlay.
    fn draw(
        &self,
        action: &DesktopAction,
        drawn: &mut Vec<ScreenAnnotation>,
        frame: &ScreenFrame,
    ) -> Step<Option<ActionOutcome>> {
        let detail = match (action.kind, &action.annotation) {
            (Kind::Annotate, Some(annotation)) => {
                drawn.push(annotation.clone());
                "Displayed annotation"
            }
            (Kind::ClearAnnotations, _) => {
                drawn.clear();
                "Cleared annotations"
            }
            _ => return Ok(None),
        };
        self.emit(drawing(drawn, frame))?;
        Ok(Some(ActionOutcome::success(action, detail)))
    }

    /// The screen as it is now, if the text whose beginning was typed can go on there with `action`.
    async fn look_at_typed(&self, action: &DesktopAction) -> Step<Option<ScreenFrame>> {
        let now = self.hand.shared.screen.fresh_frame().await.ok();
        self.hand.live()?;
        Ok(now.filter(|now| self.typed.as_ref().is_some_and(|typed| typed.goes_on(action, now))))
    }

    /// Checks one action against the screen, the safety rules and the user, then runs it. `typed` is the
    /// beginning of its text that is there already.
    async fn dispatch(
        &mut self,
        action: &DesktopAction,
        typed: &str,
        frame: &ScreenFrame,
        status: &str,
        footing: Footing,
    ) -> Step<Performed> {
        if action.kind != Kind::Wait {
            self.hand.sleep(self.hand.user_quiet_left()).await?;
        }
        let age_ms = monotonic_ms() - frame.monotonic_ms;
        if footing == Footing::Drawing {
            // The strokes before this one changed the picture, so only the window is compared.
            if let Ok(now) = self.hand.shared.screen.latest_frame().await {
                let (was, is) = (&frame.frontmost_app_id, &now.frontmost_app_id);
                if !was.is_empty() && !is.is_empty() && was != is {
                    self.hand.shared.count_stale(frame.sequence, now.sequence, "Frontmost app changed during drawing");
                    return Ok(ActionOutcome::stale(action, "Skipped stale stroke: frontmost app changed").into());
                }
            }
        } else if footing == Footing::Seen
            && needs_same_screen(action.kind)
            // A frame this young was taken for this very action, and there is another check after the
            // pointer's way.
            && !(action.kind.uses_coordinates() && age_ms < millis(self.hand.shared.config.max_first_frame_age))
            && let Err(stale) = self.hand.shared.check_frame(frame, self.target.as_ref(), !typed.is_empty(), false).await
        {
            let mut performed = Performed::stale(action, stale);
            if !typed.is_empty() {
                performed.outcome.detail = only_typed(typed, &performed.outcome.detail);
            }
            return Ok(performed);
        }
        self.hand.live()?;

        let assessment = self.hand.assess(action, frame);
        let risky = assessment.tier == RiskTier::Consequential;
        let refused = |detail: String| {
            let so_far =
                if typed.is_empty() { String::new() } else { format!(". {}", only_typed(typed, "nothing more was allowed")) };
            ActionOutcome::failure(action, detail + &so_far)
        };
        if assessment.tier == RiskTier::Forbidden {
            let problem = format!("Blocked: {}", assessment.reason);
            self.hand.shared.log(action, frame, Some(&problem));
            self.record_outcome(refused(problem))?;
            return Err(Stop::Refused("Controlling this app is not allowed.".into()));
        }
        let asks = risky && self.hand.shared.safety.confirm_consequential;
        let allowed = if asks {
            let (action, target_app) = (action.clone(), frame.frontmost_app.clone());
            self.confirm(ConfirmationSubject::Action { action, risk_reason: assessment.reason, target_app }).await
        } else {
            Ok(true)
        };
        if !matches!(allowed, Ok(true)) {
            self.hand.shared.log(action, frame, Some("You did not allow it"));
        }
        if !allowed? {
            self.record_outcome(refused("Denied by user".into()))?;
            return Err(Stop::Refused("Action denied.".into()));
        }

        self.hand.announce(action, frame, status)?;
        let aims = action.kind.uses_coordinates() && footing != Footing::Drawing;
        // The pointer's way there and the user's answer take time, so the screen is checked again.
        let approach = aims && action.primary_point().is_some();
        let keeps_field = footing == Footing::Joined && !aims;
        let named = || action.named.as_ref().and_then(|_| join::control_at(frame, action)).cloned();
        // It was found for the first action only.
        let target = self.target.take().or_else(named);
        let check = match footing {
            Footing::Joined if aims && !asks => Check::IfOlder,
            _ if aims || risky => Check::Always,
            _ => Check::Never,
        };
        let lead = Lead { approach, check, target, keeps_field, approved: asks };
        if typed.is_empty() {
            return Ok(self.hand.shared.perform(action, frame, lead, &self.hand.cancel).await);
        }
        // The whole text was judged. What is left of it goes on where the beginning ends.
        let text = action.text.as_deref().and_then(|text| text.strip_prefix(typed)).map(str::to_owned);
        let rest = DesktopAction { text, ..action.clone() };
        let mut performed = self.hand.shared.perform(&rest, frame, lead, &self.hand.cancel).await;
        if performed.outcome.succeeded {
            performed.outcome.detail = self.hand.shared.typed(action);
        } else if performed.outcome.skipped_due_to_stale_frame {
            performed.outcome.detail = only_typed(typed, &performed.outcome.detail);
        }
        Ok(performed)
    }

    /// Records what an action did. `false` means the model has to look again before anything else.
    fn accept(&mut self, performed: Performed) -> Step<bool> {
        let Performed { outcome, expired } = performed;
        self.record_outcome(outcome.clone())?;
        if outcome.cancelled {
            return Err(Stop::Cancelled);
        }
        if expired {
            return failed(EXPIRED_REPLY);
        }
        if outcome.succeeded {
            return Ok(true);
        }
        // Nothing was changed, so the model may read the error and try another way. After a failed
        // click nobody knows whether it arrived, and trying again could submit something twice.
        let harmless = matches!(outcome.kind, Kind::OpenApp | Kind::FocusApp | Kind::Move | Kind::Scroll | Kind::ScrollTo)
            || outcome.safe_to_replan;
        if outcome.skipped_due_to_stale_frame || harmless {
            return Ok(false);
        }
        let reason = shorten(&outcome.detail);
        failed(format!("Could not complete the action: {}. Check window focus and permissions.", reason.trim_end_matches('.')))
    }

    /// After an action that can change the screen, input planned for the old screen has to wait for
    /// a new look. Strokes of one drawing go on without one.
    /// `objection` tells why the next one could not follow all the same.
    fn defer_rest(&mut self, action: &DesktopAction, rest: &[DesktopAction], objection: Option<&str>) -> bool {
        let draws_on = action.kind == Kind::DrawPath && rest.first().is_some_and(|next| next.kind == Kind::DrawPath);
        if draws_on || action.kind == Kind::SystemNotify {
            return false;
        }
        let depends =
            |kind| needs_same_screen(kind) || matches!(kind, Kind::OpenApp | Kind::FocusApp | Kind::RunScript | Kind::RunRoutine);
        let before = self.outcomes.len();
        let because = objection.map(|reason| format!(": {reason}")).unwrap_or_default();
        self.outcomes.extend(rest.iter().filter(|next| depends(next.kind)).map(|next| {
            ActionOutcome::stale(next, format!("Deferred pending fresh observation after {}{because}", action.kind.as_str()))
        }));
        self.outcomes.len() > before
    }

    /// Waits for the user's answer.
    async fn confirm(&self, subject: ConfirmationSubject) -> Step<bool> {
        let pending = PendingConfirmation { id: new_id(), subject };
        let (sender, answer) = oneshot::channel();
        self.hand.with_state(|state| {
            state.confirmation = Some((pending.clone(), sender));
            state.set_assistant(AssistantState::AwaitingConfirmation(pending.clone()));
            state.emit(TurnEvent::ConfirmationRequired(pending));
        })?;
        match self.hand.cancel.run_until_cancelled(answer).await {
            Some(Ok(approved)) => Ok(self.hand.live().map(|()| approved)?),
            _ => Err(Stop::Cancelled),
        }
    }

    /// Captures the result, so that a turn cannot succeed when nobody can see what happened.
    async fn verify(
        &mut self,
        waiting_since: Option<f64>,
        limit: Duration,
        has_answered: Option<&mut (dyn FnMut(&ScreenFrame) -> bool + Send)>,
    ) -> Step<()> {
        self.show(AssistantState::Verifying)?;
        let started = monotonic_ms();
        // The application has been at it since the action, also while the model wrote the rest of its answer.
        let limit = waiting_since.map_or(limit, |since| limit.min(self.wait_left(since)));
        let seen = self.hand.look_after(self.ended_ms, limit, has_answered).await?;
        let Ok(seen) = seen else { return failed("Could not verify the result.") };
        self.result = Some(seen);
        trace::mark_since(Stage::ScreenSettled, started);
        self.hand.shared.state().samples.action_to_verification.push(monotonic_ms() - started);
        Ok(())
    }

    /// Tells the model how far a scroll went, and returns whether nothing moved at all.
    async fn measure_scroll(&mut self) -> Step<bool> {
        let (Some((action, before)), Some(now)) = (self.scrolled.take(), &self.result) else { return Ok(false) };
        let mut movement = measured(&action, &before, now);
        let first = movement;
        if movement == Movement::Still || is_short(&action, movement) {
            // The application may only be slow.
            self.hand.sleep(LATE_SCROLL).await?;
            if let Ok(later) = self.hand.shared.screen.fresh_frame().await {
                movement = measured(&action, &before, &later);
                self.result = Some(later);
            }
            self.hand.live()?;
        }
        // A view that still moves is late, and gets there without more.
        if movement == first || !is_short(&action, movement) {
            if is_short(&action, movement) {
                self.hand.sleep(self.hand.user_quiet_left()).await?;
            }
            let now = self.result.as_ref().unwrap_or(&before);
            if self.hand.shared.scroll_the_rest(&action, movement, now, &self.hand.cancel).await {
                self.hand.sleep(self.hand.shared.config.settle).await?;
                self.result = self.hand.shared.screen.fresh_frame().await.ok();
                movement = self.result.as_ref().map_or(Movement::Unsure, |now| measured(&action, &before, now));
            }
            self.hand.live()?;
        }
        if let Some(detail) = told(&action, movement)
            && let Some(outcome) = self.outcomes.iter_mut().rfind(|outcome| outcome.action_id == action.id)
        {
            outcome.detail = detail;
        }
        self.hand.with_state(|state| state.steps.scrolled(&action.id, movement))?;
        Ok(movement == Movement::Still)
    }

    // Helpers

    fn emit(&self, event: TurnEvent) -> Step<()> {
        Ok(self.hand.with_state(|state| state.emit(event))?)
    }

    fn show(&self, assistant: AssistantState) -> Step<()> {
        Ok(self.hand.with_state(|state| state.set_assistant(assistant))?)
    }

    fn record_outcome(&mut self, outcome: ActionOutcome) -> Step<()> {
        self.outcomes.push(outcome.clone());
        Ok(self.hand.with_state(|state| {
            self.hand.shared.step_ends(&mut state.progress, &outcome);
            state.emit(TurnEvent::ActionCompleted(outcome));
        })?)
    }

    /// Kept for the model, which cannot know that a part of its answer was not carried out.
    fn not_understood(&mut self) {
        self.outcomes.push(ActionOutcome::failure(&DesktopAction::new(Kind::Finish), NOT_UNDERSTOOD));
    }

    /// Whether this picture was taken so soon after the last action that its effect may be missing.
    fn awaits_effect(&self, seen: &ScreenFrame) -> bool {
        self.last_action_ms.is_some_and(|last| seen.monotonic_ms - last < EFFECT_MS)
    }

    /// What is left of the time for waiting, in a round that began at `started_ms`.
    fn wait_left_ms(&self, started_ms: f64) -> f64 {
        millis(self.hand.shared.config.max_wait) - self.waited_ms - (monotonic_ms() - started_ms)
    }

    fn wait_left(&self, started_ms: f64) -> Duration {
        from_millis(self.wait_left_ms(started_ms))
    }
}

/// The beginning of a text that was typed without its end. It is kept until the end is there or it was
/// selected to be replaced, so that no text gets its beginning twice.
struct Beginning {
    text: String,
    /// The screen that it was typed on.
    on: ScreenFrame,
    /// Something else was done since, so the cursor may no longer be at its end.
    has_moved: bool,
}

impl Beginning {
    fn is_in(&self, action: &DesktopAction) -> bool {
        action.kind == Kind::TypeText
            && !self.text.is_empty()
            && action.text.as_deref().is_some_and(|text| text.starts_with(&self.text))
    }

    /// Whether `action` can go on with it `now`, without a new look by the model.
    fn goes_on(&self, action: &DesktopAction, now: &ScreenFrame) -> bool {
        self.is_in(action) && join::lost_ground(&self.on, now).is_none() && join::keeps_field(&self.on, now)
    }

    /// How much of the text of `action` is in the field already that has the keyboard on `frame`. `Err`
    /// tells the model why the text cannot be typed.
    fn of(&self, action: &DesktopAction, frame: &ScreenFrame) -> Result<&str, String> {
        if !self.is_in(action) {
            return Ok("");
        }
        if !join::keeps_field(frame, frame) {
            return Err(only_typed(&self.text, "it is not certain which field has the keyboard now"));
        }
        if !join::keeps_field(&self.on, frame) {
            return Ok("");
        }
        if self.has_moved {
            let count = self.text.chars().count();
            return Err(format!(
                "Nothing was typed: this field already got the first {count} characters of this text, and the cursor may have \
                 moved. Select all of the field with pressKey \"a\" and [\"{}\"], then type the whole text",
                Modifier::MAIN_NAME
            ));
        }
        Ok(&self.text)
    }

    /// What is left of it after `action`, which found `typed` of its text there.
    fn after(self, action: &DesktopAction, frame: &ScreenFrame, typed: &str) -> Option<Self> {
        let is_replaced = join::selects_all(action) && join::keeps_field(&self.on, frame);
        let has_moved = self.has_moved || !matches!(action.kind, Kind::Wait | Kind::Move) && !action.kind.scrolls();
        (typed.is_empty() && !is_replaced).then_some(Self { has_moved, ..self })
    }
}

fn from_millis(ms: f64) -> Duration {
    Duration::from_secs_f64(ms.max(0.0) / 1_000.0)
}

fn drawing(annotations: &[ScreenAnnotation], frame: &ScreenFrame) -> TurnEvent {
    TurnEvent::AnnotationsUpdated {
        annotations: annotations.to_vec(),
        display: frame.display.clone(),
        image_size: (frame.image_width, frame.image_height),
    }
}

/// What a round's actions amounted to.
#[derive(Default)]
struct Acted {
    did_something: bool,
    /// Something ran whose result has to be looked at.
    used_desktop: bool,
    /// The model asked for something already done.
    duplicate: bool,
    /// Every action ran, none of them on doubtful grounds.
    complete: bool,
    /// The actions that used the desktop.
    steps: Vec<proof::Step>,
}
