//! Begins with an instruction while the user is still speaking it. The final text decides what of it counts.
//!
//! What the first of two steps opens is opened once the second one has begun. It is kept if the final text asks for
//! exactly that. Otherwise the window that was in front comes back there.
//!
//! Dropping [`Ahead`] undoes and throws away all of it.

use super::early::Ran;
use super::hand::Hand;
use super::perform::{Check, Lead};
use super::{Shared, TurnEngine, direct};
use crate::clock::monotonic_ms;
use crate::desktop_request::opens_first;
use crate::models::{DesktopAction, ModelDecision};
use crate::ports::WayBack;
use std::sync::Arc;
use tokio::sync::{mpsc, oneshot, watch};
use tokio_util::sync::{CancellationToken, DropGuard};

/// Follows one instruction from its first words to its final text.
pub struct Ahead(mpsc::UnboundedSender<News>);

enum News {
    Words(String),
    Final(String, oneshot::Sender<HeadStart>),
}

/// What of an instruction is under way when its turn begins.
#[derive(Default)]
pub struct HeadStart {
    pub(super) opening: Option<(Opening, ModelDecision)>,
}

impl TurnEngine {
    /// Uses the desktop only after `settled`, and lets go of `done` once it does not use it any more.
    pub fn listen_ahead(&self, settled: CancellationToken, done: DropGuard) -> Ahead {
        let (sender, news) = mpsc::unbounded_channel();
        let listener = Listener { shared: self.0.clone(), opening: None };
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
}

impl Listener {
    async fn run(mut self, mut news: mpsc::UnboundedReceiver<News>) {
        while let Some(news) = news.recv().await {
            match news {
                News::Words(words) => self.open(&words).await,
                News::Final(instruction, reply) => {
                    let start = self.head_start(&instruction).await;
                    if let Err(HeadStart { opening: Some((opening, _)) }) = reply.send(start) {
                        opening.undo(&self.shared).await;
                    }
                    return;
                }
            }
        }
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

    async fn head_start(&mut self, instruction: &str) -> HeadStart {
        let mut start = HeadStart::default();
        if let Some(opening) = self.opening.take() {
            match opening.asked_for_by(instruction, &self.shared).await {
                Some(decision) => start.opening = Some((opening, decision)),
                None => opening.undo(&self.shared).await,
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
struct Opened {
    ran: Ran,
    way_back: WayBack,
}

impl Opening {
    fn start(shared: Arc<Shared>, action: DesktopAction, words: &str) -> Self {
        let (sender, result) = watch::channel(None);
        let cancel = CancellationToken::new();
        let hand = Hand { shared, cancel: cancel.clone(), instruction: words.to_owned(), is_undoing: false };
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
    let may_open = hand.assess(&action, &on).tier.needs_no_answer() && hand.user_quiet_left().is_zero();
    if !may_open {
        return None;
    }
    let way_back = shared.desktop.way_back(&action).await?;
    hand.live().ok()?;
    let lead =
        Lead { approach: false, check: Check::Never, target: None, keeps_field: false, approved: false, watched_until_ms: None };
    let performed = shared.perform(&action, &on, lead, cancel).await;
    Some(Opened { ran: Ran { action, on, performed, part: None, ended_ms: monotonic_ms() }, way_back })
}
