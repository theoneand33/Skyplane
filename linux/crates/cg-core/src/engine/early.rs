//! Carries out the beginning of a decision while the model still writes the rest of it.
//!
//! Only what is harmless or reversible starts here, and each action passes the same checks as in the
//! turn's own loop. At the first one that does not, everything from there on is left to that loop,
//! which knows the whole decision.
//!
//! A text is typed as it is written. What [`typable`](safety::typable)
//! holds back is typed once the whole action was judged.

use super::follow::{Next, Trail};
use super::hand::Hand;
use super::perform::{Check, Lead, Performed};
use super::repeats::{Fingerprint, Repeats};
use super::watched::Typed;
use super::{join, log};
use crate::clock::monotonic_ms;
use crate::models::{ActionOutcome, DesktopAction, DesktopActionKind as Kind, Reach, ScreenAnnotation, ScreenFrame};
use crate::ports::{DecisionChunk, DesktopError};
use crate::safety;
use crate::trace::{self, Stage};
use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

/// How long a look at the field counts while a text is being written.
const PAUSE_MS: f64 = 500.0;
/// A shorter beginning is not worth typing early, and too short to recognise when the text comes again.
const MIN_START: usize = 12;

/// An action that already ran.
#[derive(Debug, Clone)]
pub(super) struct Ran {
    pub action: DesktopAction,
    /// The screen it was judged on.
    pub on: ScreenFrame,
    pub performed: Performed,
    /// The beginning of its text, if only that was typed.
    pub part: Option<String>,
    pub ended_ms: f64,
}

/// What already happened while the model was still writing its decision: drawings shown and actions
/// run. Dropping it stops the running one.
pub(super) struct Early {
    hand: Hand,
    slot: Mutex<Slot>,
}

#[derive(Default)]
pub(super) struct Slot {
    pub annotations: Vec<ScreenAnnotation>,
    worker: Option<(mpsc::UnboundedSender<Written>, JoinHandle<Vec<Ran>>)>,
}

/// What the worker is told, in the order in which it was written.
enum Written {
    /// Where the first click will be.
    Aim(DesktopAction),
    Part(Part),
}

/// A part of the decision's actions.
struct Part {
    index: usize,
    action: DesktopAction,
    /// Its text is still being written.
    is_open: bool,
}

/// What was written and is not carried out yet.
struct Inbox {
    /// What was looked at ahead of its turn, and comes again.
    returned: VecDeque<Written>,
    written: mpsc::UnboundedReceiver<Written>,
}

impl Inbox {
    async fn recv(&mut self) -> Option<Written> {
        match self.returned.pop_front() {
            Some(returned) => Some(returned),
            None => self.written.recv().await,
        }
    }

    /// The text that is action `index`, once all of it is written. `None` if that is something else. Everything
    /// comes again all the same.
    async fn text_ahead(&mut self, index: usize) -> Option<DesktopAction> {
        let mut seen = VecDeque::new();
        let text = loop {
            let next = self.recv().await;
            let text = match &next {
                Some(Written::Part(part)) if part.index == index && part.action.kind == Kind::TypeText => {
                    Some((part.action.clone(), part.is_open))
                }
                _ => None,
            };
            seen.extend(next);
            match text {
                Some((_, true)) => {}
                Some((text, false)) => break Some(text),
                None => break None,
            }
        };
        seen.append(&mut self.returned);
        self.returned = seen;
        text
    }
}

impl Slot {
    pub fn has_begun(&self) -> bool {
        self.worker.is_some()
    }
}

impl Early {
    pub fn new(turn: &Hand) -> Self {
        Self { hand: turn.child(), slot: Mutex::default() }
    }

    pub fn lock(&self) -> MutexGuard<'_, Slot> {
        self.slot.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes a part of the decision. The first one starts the work, if it may.
    pub fn receive(&self, chunk: DecisionChunk, frame: &ScreenFrame, repeats: &Repeats) {
        let part = match chunk {
            DecisionChunk::Aim(action) => {
                let _ = self.worker(&mut self.lock(), frame, repeats).send(Written::Aim(action));
                return;
            }
            DecisionChunk::Action { action, index } => Part { index, action, is_open: false },
            DecisionChunk::Text { text, index } => {
                Part { index, action: DesktopAction { text: Some(text), ..DesktopAction::new(Kind::TypeText) }, is_open: true }
            }
            _ => return,
        };
        let mut slot = self.lock();
        if slot.worker.is_none()
            && !(part.index == 0 && (part.is_open || self.new_worker(frame, repeats).may_run(&part.action, frame)))
        {
            return;
        }
        // It may have stopped already.
        let _ = self.worker(&mut slot, frame, repeats).send(Written::Part(part));
    }

    fn new_worker(&self, frame: &ScreenFrame, repeats: &Repeats) -> Worker {
        Worker { hand: self.hand.clone(), seen: frame.clone(), repeats: repeats.clone(), ran: Vec::new(), aimed: None }
    }

    /// The worker, which starts when it is first needed.
    fn worker<'s>(&self, slot: &'s mut Slot, frame: &ScreenFrame, repeats: &Repeats) -> &'s mpsc::UnboundedSender<Written> {
        let (sender, _) = slot.worker.get_or_insert_with(|| {
            let (sender, written) = mpsc::unbounded_channel();
            (sender, tokio::spawn(self.new_worker(frame, repeats).run(written)))
        });
        sender
    }

    /// What ran, once the last of it has ended, and everything drawn.
    pub async fn finish(self) -> (Vec<Ran>, Vec<ScreenAnnotation>) {
        let Slot { annotations, worker } = std::mem::take(&mut *self.lock());
        let Some((parts, worker)) = worker else { return (Vec::new(), annotations) };
        drop(parts);
        match worker.await {
            Ok(ran) => (ran, annotations),
            Err(failure) => std::panic::resume_unwind(failure.into_panic()),
        }
    }
}

impl Drop for Early {
    fn drop(&mut self) {
        self.hand.cancel.cancel();
    }
}

struct Worker {
    hand: Hand,
    /// The screen that the model saw.
    seen: ScreenFrame,
    repeats: Repeats,
    ran: Vec<Ran>,
    /// The first click, once the pointer is where it will be.
    aimed: Option<DesktopAction>,
}

impl Worker {
    async fn run(mut self, written: mpsc::UnboundedReceiver<Written>) -> Vec<Ran> {
        let mut written = Inbox { returned: VecDeque::new(), written };
        while let Some(next) = written.recv().await {
            let part = match next {
                Written::Part(part) => part,
                Written::Aim(action) => {
                    self.point_at(action).await;
                    continue;
                }
            };
            if part.index < self.ran.len() {
                continue;
            }
            if part.index > self.ran.len() {
                break;
            }
            let Some((on, action)) = self.ground(&part.action).await else { break };
            let part = Part { action, ..part };
            if !part.is_open
                && let Some(both) = self.replace(&part, &mut written, &on).await
            {
                for ran in both {
                    self.record(ran);
                }
                continue;
            }
            let ran = if part.is_open {
                self.type_along(part, &mut written, on).await
            } else if self.may_run(&part.action, &on) {
                self.perform(part.action, on).await
            } else {
                None
            };
            let Some(ran) = ran else { break };
            let goes_on = ran.performed.outcome.succeeded && ran.part.is_none();
            self.record(ran);
            if !goes_on {
                break;
            }
        }
        self.ran
    }

    fn record(&mut self, ran: Ran) {
        let seen = Fingerprint::new(&ran.action, &ran.on);
        self.repeats.record(&ran.action, seen, &ran.on);
        self.ran.push(ran);
    }

    /// Replaces all of a field with the text after `select`, see [`Hand::replace`]. That text may have been written
    /// already; then `written` skips it by its index.
    async fn replace(&self, select: &Part, written: &mut Inbox, on: &ScreenFrame) -> Option<[Ran; 2]> {
        if !self.hand.may_replace(&select.action, on) || !self.may_run(&select.action, on) {
            return None;
        }
        let typing = self.hand.cancel.run_until_cancelled(written.text_ahead(select.index + 1)).await.flatten()?;
        // The text can have taken seconds.
        if !self.may_run(&typing, on) || self.changed(&typing, on, false).await.is_some() {
            return None;
        }
        self.hand.replace(&select.action, &typing, on).await.ok().flatten()
    }

    /// Brings the pointer to where a click will be, whose reason is not known yet. It presses nothing.
    async fn point_at(&mut self, click: DesktopAction) {
        if !self.ran.is_empty() || !self.may_run(&click, &self.seen) {
            return;
        }
        let Hand { shared, cancel, .. } = &self.hand;
        let _in_use = shared.desktop_in_use.lock().await;
        if !cancel.is_cancelled() && matches!(shared.desktop.prepare_pointer(&click, &self.seen, cancel).await, Ok(true)) {
            self.aimed = Some(click);
        }
    }

    /// The screen that `action` rests on, and `action` as it is there.
    async fn ground(&self, action: &DesktopAction) -> Option<(ScreenFrame, DesktopAction)> {
        let last = self.ran.last();
        if last.is_some_and(|last| !join::can_follow(&last.action, action)) {
            return None;
        }
        let since_ms = last.map_or_else(monotonic_ms, |last| last.ended_ms);
        let last = last.map(|last| join::Step { action: &last.action, on: &last.on });
        match self.hand.follow(Trail { seen: &self.seen, last, since_ms, is_told: false }, action).await.ok()? {
            Next::Ready(ready) => Some(*ready),
            Next::Unclear(..) => None,
        }
    }

    /// Only a harmless or reversible action may run before the whole decision is known.
    fn may_run(&self, action: &DesktopAction, on: &ScreenFrame) -> bool {
        let shared = &self.hand.shared;
        let seen = Fingerprint::new(action, on);
        action.kind != Kind::Wait
            && action.kind.reach() != Reach::Engine
            && self.repeats.objection(action, &seen, on, shared.config.max_hash_delta).is_none()
            && self.hand.assess(action, on).tier.needs_no_answer()
            && self.hand.user_quiet_left().is_zero()
    }

    async fn perform(&mut self, action: DesktopAction, on: ScreenFrame) -> Option<Ran> {
        let what = |action: &DesktopAction| (action.kind, action.start());
        let aimed = self.aimed.take().filter(|aimed| what(aimed) == what(&action));
        // The executor knows by the id that its pointer is there.
        let id = aimed.as_ref().map_or_else(|| action.id.clone(), |aimed| aimed.id.clone());
        let action = DesktopAction { id, ..action };
        self.hand.announce(&action, &on, action.kind.as_str()).ok()?;
        let is_first = self.ran.is_empty();
        let aims = action.kind.uses_coordinates();
        let lead = Lead {
            approach: aims && action.primary_point().is_some() && aimed.is_none(),
            check: match action.kind {
                kind if is_first && kind.is_input() => Check::Always,
                _ if aims => Check::IfOlder,
                _ => Check::Never,
            },
            target: action.named.as_ref().and_then(|_| join::control_at(&on, &action)).cloned(),
            keeps_field: false,
            approved: false,
            watched_until_ms: self.watched_until(&action, &on),
        };
        let performed = self.hand.shared.perform(&action, &on, lead, &self.hand.cancel).await;
        let part = performed.part.clone();
        Some(Ran { action, on, performed, part, ended_ms: monotonic_ms() })
    }

    fn watched_until(&self, action: &DesktopAction, on: &ScreenFrame) -> Option<f64> {
        let last = self.ran.last()?;
        self.hand.watched_until(join::Step { action: &last.action, on: &last.on }, last.ended_ms, action, on)
    }

    /// Types a text while it is being written. `None` if nothing of it was typed.
    async fn type_along(&self, part: Part, parts: &mut Inbox, on: ScreenFrame) -> Option<Ran> {
        let shared = &self.hand.shared;
        let _in_use = shared.desktop_in_use.lock().await;
        let started = monotonic_ms();
        let (sender, pieces) = mpsc::unbounded_channel();
        let watched_until_ms = self.watched_until(&part.action, &on);
        let feed = self.feed(part, parts, &on, sender);
        let typing = shared.type_watched(pieces, &on, watched_until_ms, &self.hand.cancel);
        let (Typed { count: typed, end, lost }, fed) = tokio::join!(typing, feed);
        let Fed { action, whole, reason } = fed;
        // A stop ends the feed too, and the desktop may take that for the end of the text.
        let is_stopped = !whole && self.hand.cancel.is_cancelled();
        let end = if is_stopped { end.and(Err(DesktopError::Cancelled)) } else { end };
        if typed == 0 && end.is_ok() {
            return None;
        }
        // As the executor counts them.
        let text = action.text.as_deref().unwrap_or_default().replace("\r\n", "\n");
        let count = text.chars().count();
        let so_far: String = text.chars().take(typed).collect();
        let (outcome, part) = match end {
            Ok(()) if whole && typed == count => (ActionOutcome::success(&action, shared.typed(&action)), None),
            Ok(()) => (only_typed(ActionOutcome::stale(&action, lost.unwrap_or(reason)), &so_far), Some(so_far)),
            Err(DesktopError::Cancelled) => (ActionOutcome::cancelled(&action), Some(so_far)),
            Err(DesktopError::Failed(detail)) => (ActionOutcome::failure(&action, detail), Some(so_far)),
        };
        if typed > 0 {
            // This much is certain, however it ended.
            let done = DesktopAction { text: Some(text.chars().take(typed).collect()), ..action.clone() };
            shared.log(&done, &on, None);
        }
        // After a mere break the turn types the rest, which is listed then.
        if !outcome.skipped_due_to_stale_frame
            && let Some(problem) = log::problem(&outcome, &on)
        {
            shared.log(&action, &on, Some(&problem));
        }
        let ended_ms = monotonic_ms();
        Some(Ran { action, on, performed: outcome.took(ended_ms - started).into(), part, ended_ms })
    }

    /// Hands on what may be typed of a text that is still being written.
    async fn feed(&self, first: Part, parts: &mut Inbox, on: &ScreenFrame, pieces: mpsc::UnboundedSender<String>) -> Fed {
        let Part { index, mut action, mut is_open } = first;
        let (mut given, mut looked_ms) = (0, None);
        loop {
            let text = action.text.clone().unwrap_or_default();
            let ready = if is_open { self.typable(&text, on, given > 0) } else { self.rest(&action, on, given > 0) };
            if ready.is_none() && !is_open {
                return Fed { action, whole: false, reason: "the rest needs a check of its own" };
            }
            if let Some(end) = ready.filter(|end| *end > given) {
                if looked_ms.is_none_or(|last| monotonic_ms() - last > PAUSE_MS) {
                    if let Some(reason) = self.changed(&action, on, given > 0).await {
                        return Fed { action, whole: false, reason };
                    }
                    looked_ms = Some(monotonic_ms());
                    if given == 0 {
                        trace::mark(Stage::SafetyChecked);
                        if self.hand.announce(&action, on, action.kind.as_str()).is_err() {
                            return Fed { action, whole: false, reason: "it was stopped" };
                        }
                    }
                }
                if pieces.send(text[given..end].to_owned()).is_err() {
                    return Fed { action, whole: false, reason: "it was stopped" };
                }
                given = end;
            }
            if !is_open {
                return Fed { action, whole: given == text.len(), reason: "" };
            }
            let next = self.hand.cancel.run_until_cancelled(parts.recv()).await.flatten();
            let goes_on = |next: &Part| {
                next.index == index
                    && next.action.kind == Kind::TypeText
                    && next
                        .action
                        .text
                        .as_deref()
                        .is_some_and(|text| text.starts_with(&action.text.as_deref().unwrap_or_default()[..given]))
            };
            let next = next.and_then(|next| if let Written::Part(part) = next { Some(part) } else { None });
            match next.filter(goes_on) {
                Some(next) => (action, is_open) = (DesktopAction { id: action.id, ..next.action }, next.is_open),
                None => return Fed { action, whole: false, reason: "the rest of your answer was not as expected" },
            }
        }
    }

    /// How much of a text may be typed that has not ended yet. `None` if none of it may. If nobody can tell
    /// which field has the keyboard, a text that breaks off could not be continued.
    fn typable(&self, text: &str, on: &ScreenFrame, has_begun: bool) -> Option<usize> {
        let ready = safety::typable(text, Hand::target(on));
        let may_begin = || {
            ready.chars().count() >= MIN_START
                && join::keeps_field(on, on)
                && !self.repeats.may_be_typed_again(text, on)
                && self.hand.user_quiet_left().is_zero()
        };
        (has_begun || may_begin()).then_some(ready.len())
    }

    /// How much of a text may be typed once all of it is known: everything or nothing more.
    fn rest(&self, action: &DesktopAction, on: &ScreenFrame, has_begun: bool) -> Option<usize> {
        let is_allowed = if has_begun { self.hand.judge(action, on).tier.needs_no_answer() } else { self.may_run(action, on) };
        is_allowed.then(|| action.text.as_deref().unwrap_or_default().len())
    }

    /// Why the keys would no longer reach what they were meant for.
    async fn changed(&self, typing: &DesktopAction, on: &ScreenFrame, has_begun: bool) -> Option<&'static str> {
        let shared = &self.hand.shared;
        let last = self.ran.last().map(|last| join::Step { action: &last.action, on: &last.on });
        if !has_begun
            && let Some(last) = last
            && self.hand.is_still_selected(last, typing).await
        {
            return None;
        }
        if !has_begun && self.ran.is_empty() {
            return shared.check_frame(on, None, true, false).await.is_err().then_some("the screen changed");
        }
        if !has_begun && monotonic_ms() - on.monotonic_ms < PAUSE_MS {
            return None;
        }
        let Ok(now) = shared.screen.fresh_frame().await else { return Some("the screen could not be seen") };
        // Completions may open below a text. As long as the field has the keys they change nothing.
        let lost = if has_begun { join::other_window(on, &now) } else { join::lost_ground(on, &now) };
        lost.or_else(|| (!join::keeps_field(on, &now)).then_some("another field may have the keyboard"))
    }
}

/// What became of a text.
struct Fed {
    /// With all of its text that was seen.
    action: DesktopAction,
    /// The text ended, and all of it was handed on.
    whole: bool,
    /// Why not, if it was not.
    reason: &'static str,
}

/// `outcome` of a text of which only `so_far` was typed. Without the advice the model would start again from the first
/// character.
pub(super) fn only_typed(outcome: ActionOutcome, so_far: &str) -> ActionOutcome {
    const TYPE_ON: &str =
        "To go on, answer with only this typeText and its whole text again: what is there already is not typed twice";
    ActionOutcome { detail: typed_until(so_far, &outcome.detail), advice: Some(TYPE_ON), ..outcome }
}

pub(super) fn typed_until(so_far: &str, reason: &str) -> String {
    let count = so_far.chars().count();
    let last: String = so_far.chars().skip(count.saturating_sub(24)).collect();
    format!("Only the first {count} characters were typed, up to {last:?}: {reason}")
}
