//! One turn: the rounds of looking, deciding and acting that carry out one instruction.

mod acting;
mod budget;
mod replay;

pub(super) use replay::Taught;

use super::ahead::HeadStart;
use super::context::{Asked, HISTORY_IN_CONTEXT};
use super::early::{Early, Ran};
use super::hand::{Cancelled, Hand};
use super::proof;
use super::record::Record;
use super::repeats::Repeats;
use super::scrolling::{LastScroll, is_short, measured, told};
use super::{Fault, STEP_LIMIT_REPLY, STILL_WAITING_REPLY, Shared, Source, TurnEnd, TurnResult, undo};
use crate::clock::monotonic_ms;
use crate::controls::Control;
use crate::memory::{MemoryScope, TaskRecord, TaskState, Unfinished};
use crate::models::{
    ActionOutcome, AssistantState, ConfirmationSubject, DesktopAction, DesktopActionKind as Kind, ModelDecision,
    PendingConfirmation, Rect2D, ScreenAnnotation, ScreenFrame, TurnContext, TurnEvent, new_id,
};
use crate::movement::Movement;
use crate::ports::{DecisionChunk, ProviderError};
use crate::trace::{self, Stage};
use crate::vocabulary;
use acting::{Acted, Beginning};
use budget::Budget;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

const UNVERIFIED_REPLY: &str = "Could not verify the task in this turn.";
const NOT_IN_FRONT: &str = "This was opened already, but it is not seen in front yet, so look at whether it is there or still \
                            loading before you open anything again";
const NOT_UNDERSTOOD: &str = "An action of your answer could not be understood. Neither it nor anything after it was done. Files cannot be \
                              dropped by their path: use the application's file picker.";
const NOTHING_MOVED_REPLY: &str = "Nothing moved. This may be the end of it.";
const EXPIRED_REPLY: &str = "Screen capture expired before acting.";
/// How many small steps make one of another model.
const SMALL_STEPS: usize = 4;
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
    record: Record,
    /// The last thing the assistant said.
    reply: String,
    /// What the last decision was about, in a few words.
    status: String,
    rounds: usize,
    budget: Budget,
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
    /// The application that this round's step of a routine opens without the model.
    opens: Option<String>,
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
}

/// Why a turn ended without success.
enum Stop {
    Cancelled,
    /// Neither the instruction nor the screen is at fault; shown as an error.
    Error(String),
    /// The same. A part of the model's answer may have been good.
    Fault(Fault),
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
        let instruction = instruction.to_owned();
        let hand = Hand { shared, cancel, instruction, is_undoing };
        Self { left, is_recorded, ..Self::with(hand, task, begun, None) }
    }

    fn with(hand: Hand, task: TaskRecord, begun: HeadStart, taught: Option<Taught>) -> Self {
        let takes_small_steps = hand.shared.state().provider.capabilities().takes_small_steps;
        let config = &hand.shared.config;
        let budget = Budget::new(config.max_steps * if takes_small_steps { SMALL_STEPS } else { 1 }, config.max_wait);
        Self {
            hand,
            begun,
            taught,
            id: new_id(),
            task,
            left: None,
            is_recorded: false,
            outcomes: Vec::new(),
            record: Record::default(),
            reply: String::new(),
            status: String::new(),
            rounds: 0,
            budget,
            takes_small_steps,
            decisions: 0,
            display_bounds: None,
            last_action_ms: None,
            ended_ms: 0.0,
            result: None,
            target: None,
            opens: None,
            is_direct: false,
            needs_picture: false,
            acted_on: None,
            scrolled: None,
            repeats: Repeats::default(),
            typed: None,
        }
    }

    pub(super) async fn run(mut self) -> TurnResult {
        trace::mark(Stage::TurnStarted);
        let end = self.rounds().await;
        if let Some(result) = &self.result {
            self.record.seen(result);
        }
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
        let mut fault = None;
        let (end, reply) = match end {
            _ if self.hand.cancel.is_cancelled() => (TurnEnd::Cancelled, "Cancelled".to_owned()),
            Err(Stop::Cancelled) => (TurnEnd::Cancelled, "Cancelled".to_owned()),
            Err(Stop::Error(message)) => {
                idle = AssistantState::Error(message.clone());
                (TurnEnd::Failed, message)
            }
            Err(Stop::Fault(what)) => {
                let message = what.to_string();
                idle = AssistantState::Error(message.clone());
                fault = Some(what);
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
                // The task is not over while something from before this instruction is still left.
                let left = self.hand.shared.remember(self.hand.shared.memory.unfinished(self.task.id)).flatten();
                let now = if left.is_some() { TaskState::Interrupted } else { TaskState::Completed };
                self.hand.shared.update_task(self.task.id, now, Some(&reply));
            }
            TurnEnd::Failed => self.hand.shared.update_task(self.task.id, TaskState::Active, Some(&reply)),
            TurnEnd::Cancelled => {}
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
            fault,
            outcomes: self.outcomes,
            deeds: self.record.into_deeds(),
            steps: self.decisions,
            can_continue,
            can_retry: end == TurnEnd::Failed && !is_refused,
        }
    }

    async fn rounds(&mut self) -> Step<()> {
        loop {
            if !self.budget.has_steps() {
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
                Round::Step => self.budget.count_step(),
                Round::Waited => self.budget.count_wait(started),
            }
            self.rounds += 1;
        }
    }

    /// Goes on with this turn if the user allows it. After a "no" the task can still be continued later.
    async fn ask_for_more_steps(&mut self) -> Step<()> {
        let count = self.budget.at_once();
        let used = format!("The task is not finished after {} steps.", self.budget.steps());
        let reason = if self.status.is_empty() { used } else { format!("{used} Last step: {}", self.status) };
        if !self.confirm(ConfirmationSubject::MoreSteps { count, reason }).await? {
            return failed(STEP_LIMIT_REPLY);
        }
        self.budget.extend();
        self.repeats = Repeats::default();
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
        let frame = self.observe().await?;
        self.record.seen(&frame);
        let early = Early::new(&self.hand);
        if let Some((decision, ran)) = self.put_back(&frame).await? {
            self.present(&decision, &frame, &early)?;
            let acted = self.act(&decision, &frame, [ran].into(), Vec::new(), None).await?;
            return self.conclude(&decision, acted, None).await;
        }
        if let Some((decision, ran)) = self.opened().await? {
            self.present(&decision, &frame, &early)?;
            self.hand.announce(&ran.action, &ran.on, &decision.status_label)?;
            let acted = self.act(&decision, &frame, [ran].into(), Vec::new(), None).await?;
            return self.conclude(&decision, acted, None).await;
        }
        let decided = self.decide(&frame, &early).await;
        let is_waiting = |decision: &ModelDecision| {
            let planned = || decision.actions.iter().take_while(|a| a.kind != Kind::Finish);
            planned().next().is_some() && planned().all(|a| a.kind == Kind::Wait)
        };
        let (decision, ran, drawn) = match decided {
            Ok(decision) => {
                if is_waiting(&decision) && !self.budget.can_wait(started_ms) {
                    return failed(STILL_WAITING_REPLY);
                }
                let presented = self.present(&decision, decision.seen.as_deref().unwrap_or(&frame), &early);
                if presented.is_err() {
                    early.stop();
                }
                let (ran, drawn) = early.finish().await;
                self.keep(&ran);
                presented?;
                (decision, ran, drawn)
            }
            Err(Stop::Fault(fault)) => {
                let (ran, drawn) = early.finish().await;
                self.keep(&ran);
                if ran.is_empty() {
                    return Err(Stop::Fault(fault));
                }
                // The beginning of the answer was good and has been acted on, so the model hears about that.
                // A text that broke off is no action of it.
                let whole = ran.iter().filter(|ran| ran.part.is_none());
                let actions = whole.map(|ran| ran.action.clone()).collect();
                (ModelDecision { actions, is_cut: true, ..ModelDecision::default() }, ran, drawn)
            }
            Err(stop) => {
                early.stop();
                self.keep(&early.finish().await.0);
                return Err(stop);
            }
        };
        // A model that went on looking means the places of what it saw last, so everything is judged and checked on that.
        let frame = decision.seen.as_deref().cloned().unwrap_or(frame);
        let (decision, waiting) = (&decision, is_waiting(&decision));

        if ran.is_empty() && decision.is_cut && decision.actions.is_empty() {
            self.not_understood();
            return if self.budget.count_empty() { Ok(Round::Step) } else { failed(UNVERIFIED_REPLY) };
        }
        if ran.is_empty() && decision.actions.iter().all(|a| a.kind == Kind::Finish) {
            return self.nothing_to_do(decision, &frame, started_ms).await;
        }
        let waiting_since = waiting.then_some(started_ms);
        let acted = self.act(decision, &frame, ran.into(), drawn, waiting_since).await?;
        self.conclude(decision, acted, waiting_since).await
    }

    /// Records what was done outside of [`dispatch`](Self::dispatch), such as before the whole decision was known.
    pub(super) fn keep(&mut self, ran: &[Ran]) {
        for Ran { action, on, performed, part, ended_ms } in ran {
            if part.is_some() && performed.outcome.skipped_due_to_stale_frame {
                self.record.begun_text(action, on, *ended_ms);
            } else {
                self.record.ended(action, on, &performed.outcome, *ended_ms);
            }
        }
    }

    /// Looks at what the round's actions did, and tells how it ended.
    async fn conclude(&mut self, decision: &ModelDecision, acted: Acted, waiting_since: Option<f64>) -> Step<Round> {
        self.hand.live()?;
        let opens = self.opens.take();
        let goal = proof::Goal { steps: &acted.steps, shows: decision.shows.as_deref(), front: opens.as_deref() };
        // An answer that broke off between two actions did so on a new look.
        if acted.used_desktop && self.result.is_none() {
            // Without an end that anybody has to see there is nothing to wait for.
            let is_last = acted.complete && decision.done && self.scrolled.is_none();
            let shared = self.hand.shared.clone();
            if goal.front.is_some() {
                // The next step looks at it, so it also gets the time to draw itself.
                self.hand.sleep(shared.config.settle).await?;
            }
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
            return if self.budget.count_duplicate() { Ok(round) } else { failed(UNVERIFIED_REPLY) };
        }
        if acted.did_something {
            self.budget.has_done_something();
        }
        let is_shown = || {
            self.result.as_ref().is_some_and(|now| {
                goal.is_reached(now) || self.hand.is_undoing && self.hand.shared.shows_undone(&acted.steps, now)
            })
        };
        let is_done = acted.complete && decision.done && !is_stuck && (!decision.needs_verification || is_shown());
        if goal.front.is_some()
            && acted.complete
            && !is_done
            && let Some(outcome) = self.outcomes.last_mut()
        {
            outcome.detail = format!("{}. {NOT_IN_FRONT}", outcome.detail);
        }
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
        frame.map_err(|error| Stop::Fault(Fault::new(Source::Screen, error.to_string())))
    }

    /// What this instruction opened before the user had finished it, once that is over.
    async fn opened(&mut self) -> Step<Option<(ModelDecision, Ran)>> {
        let Some((opening, decision)) = self.begun.opening.take() else { return Ok(None) };
        self.show(AssistantState::Thinking { label: decision.status_label.clone() })?;
        let ran = self.hand.cancel.run_until_cancelled(opening.ran()).await.flatten();
        self.keep(ran.as_slice());
        self.hand.live()?;
        Ok(ran.map(|ran| (decision, ran)))
    }

    /// Gives a field its old text back, if the user asks to take that back and the last step replaced it without the keyboard.
    async fn put_back(&mut self, frame: &ScreenFrame) -> Step<Option<(ModelDecision, Ran)>> {
        // Whoever taught it saw another screen.
        if !self.hand.is_undoing || self.rounds > 0 || self.taught.is_some() {
            return Ok(None);
        }
        let old = self.hand.shared.state().steps.last().and_then(|last| undo::old_text(last, frame));
        let Some((replaced, old)) = old else { return Ok(None) };
        self.hand.sleep(self.hand.user_quiet_left()).await?;
        if self.hand.shared.check_frame(frame, None, true, false).await.is_err() {
            return Ok(None);
        }
        let Some(ran) = self.hand.put_back(old, &replaced, frame).await? else { return Ok(None) };
        self.keep(std::slice::from_ref(&ran));
        self.is_direct = true;
        // The field has told that it holds just the old text, so there is nothing left to prove.
        let actions = vec![ran.action.clone()];
        Ok(Some((ModelDecision { status_label: "Undoing".into(), actions, done: true, ..ModelDecision::default() }, ran)))
    }

    async fn decide(&mut self, frame: &ScreenFrame, early: &Early) -> Step<ModelDecision> {
        let desktop = &*self.hand.shared.desktop;
        let (last_scroll, last_step) = self.hand.shared.what_was_last();
        let direct = match &self.taught {
            // Whoever taught it saw that the screen was right for it. Now the model has to, unless any screen is.
            Some(taught) if self.rounds == 0 => {
                super::direct::taught_opening(&taught.instruction, desktop).await.map(|(decision, front)| {
                    self.opens = Some(front);
                    super::direct::Direct { decision, target: None }
                })
            }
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
        self.record.has_direct |= self.is_direct;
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
            return Ok(direct.decision);
        }
        let display_changed =
            self.display_bounds.replace(frame.display.bounds).is_some_and(|bounds| bounds != frame.display.bounds);
        let mut result = self.ask(frame, early, display_changed).await;
        if let Ok(ModelDecision { needs_picture: true, .. }) = &result
            && !std::mem::replace(&mut self.needs_picture, true)
        {
            self.hand.live()?;
            result = self.ask(frame, early, display_changed).await;
        }
        self.hand.live()?;
        match result {
            Ok(decision) => Ok(decision),
            Err(ProviderError::Cancelled) => Err(Stop::Cancelled),
            Err(ProviderError::UserFacing(message)) => Err(Stop::Error(message)),
            Err(ProviderError::Other(message)) => Err(Stop::Fault(Fault::new(Source::Model, message))),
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
            max_steps: self.budget.last_round(self.rounds),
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
    fn present(&mut self, decision: &ModelDecision, frame: &ScreenFrame, early: &Early) -> Step<()> {
        self.emit(TurnEvent::ModelDecision(decision.clone()))?;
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
        // Watching something that moves is waiting.
        let progress = self.budget.sees_progress(frame, config.max_hash_delta);
        if progress && !self.budget.can_wait(started_ms) {
            return failed(STILL_WAITING_REPLY);
        }
        if !self.budget.count_empty() {
            return failed(reply_or(UNVERIFIED_REPLY));
        }
        let pause =
            if progress { config.settle.max(config.progress_poll).min(self.budget.wait_left(started_ms)) } else { config.settle };
        self.show(AssistantState::Verifying)?;
        self.hand.sleep(pause).await?;
        Ok(if progress { Round::Waited } else { Round::Step })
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
        let limit = waiting_since.map_or(limit, |since| limit.min(self.budget.wait_left(since)));
        let seen = self.hand.look_after(self.ended_ms, limit, has_answered).await?;
        let Ok(seen) = seen else { return failed("Could not verify the result.") };
        self.result = Some(seen);
        trace::mark_since(Stage::ScreenSettled, started);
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
}

fn drawing(annotations: &[ScreenAnnotation], frame: &ScreenFrame) -> TurnEvent {
    TurnEvent::AnnotationsUpdated {
        annotations: annotations.to_vec(),
        display: frame.display.clone(),
        image_size: (frame.image_width, frame.image_height),
    }
}
