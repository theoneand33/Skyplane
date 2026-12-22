//! One turn: the rounds of looking, deciding and acting that carry out one instruction.

use super::fence::{is_unchanged, millis};
use super::join;
use super::perform::{Lead, Performed, needs_same_screen, preview_point};
use super::repeats::{Fingerprint, Repeats};
use super::{STEP_LIMIT_REPLY, STILL_WAITING_REPLY, Shared, State, TurnEnd, TurnResult};
use crate::clock::{monotonic_ms, unix_seconds};
use crate::controls::Control;
use crate::memory::{MemoryScope, TaskRecord, TaskState};
use crate::models::{
    ActionOutcome, AssistantState, DesktopAction, DesktopActionKind as Kind, ModelDecision, PendingConfirmation, Rect2D,
    ScreenAnnotation, ScreenFrame, TurnContext, TurnEvent, new_id,
};
use crate::ports::{DecisionChunk, ProviderError};
use crate::safety::{RiskTier, Target};
use crate::trace::{self, Stage};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

const UNVERIFIED_REPLY: &str = "Could not verify the task in this turn.";
const NOT_UNDERSTOOD: &str = "An action of your answer could not be understood. Neither it nor anything after it was done.";
const EXPIRED_REPLY: &str = "Screen capture expired before acting.";
/// Rounds in a row that only look at an unchanged screen.
const MAX_EMPTY_STEPS: usize = 2;
/// Rounds in which the model asked for something already done.
const MAX_DUPLICATE_STEPS: usize = 2;
const HISTORY_IN_CONTEXT: usize = 10;
/// Waits the executor honours, in milliseconds.
const MIN_WAIT_MS: i64 = 10;
const MAX_WAIT_MS: i64 = 5_000;
const DEFAULT_WAIT_MS: i64 = 250;
/// A picture this soon after an action may not show yet what the action did.
const EFFECT_MS: f64 = 2_000.0;

pub(super) struct Turn {
    shared: Arc<Shared>,
    cancel: CancellationToken,
    id: String,
    instruction: String,
    task: TaskRecord,
    started_ms: f64,
    outcomes: Vec<ActionOutcome>,
    /// The last thing the assistant said.
    reply: String,
    /// Rounds so far, and how many of them counted against `max_steps`.
    rounds: usize,
    steps: usize,
    decisions: usize,
    first_action_seen: bool,
    display_bounds: Option<Rect2D>,
    /// When the last action ended. Waiting is none.
    last_action_ms: Option<f64>,
    /// The screen after the last action, which the next round starts from.
    result: Option<ScreenFrame>,
    /// The control this round's click was matched to by its label, without the model.
    target: Option<Control>,
    repeats: Repeats,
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
    Failed(String),
}

type Step<T> = Result<T, Stop>;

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
    pub(super) fn new(shared: Arc<Shared>, cancel: CancellationToken, instruction: &str) -> Self {
        let task = shared.task_for(instruction);
        shared.remember(shared.memory.append_history(task.id, "user", instruction));
        Self {
            shared,
            cancel,
            id: new_id(),
            instruction: instruction.to_owned(),
            task,
            started_ms: monotonic_ms(),
            outcomes: Vec::new(),
            reply: String::new(),
            rounds: 0,
            steps: 0,
            decisions: 0,
            first_action_seen: false,
            display_bounds: None,
            last_action_ms: None,
            result: None,
            target: None,
            repeats: Repeats::default(),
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
        if end.is_err() && !self.cancel.is_cancelled() {
            // After an interruption this is up to `interrupt`: another turn may hold keys by now.
            self.shared.desktop.release_all_held_inputs().await;
        }
        let mut state = self.shared.state();
        let mut idle = AssistantState::Idle;
        let (end, reply) = match end {
            _ if self.cancel.is_cancelled() => (TurnEnd::Cancelled, "Cancelled".to_owned()),
            Err(Stop::Cancelled) => (TurnEnd::Cancelled, "Cancelled".to_owned()),
            Err(Stop::Error(message)) => {
                idle = AssistantState::Error(message.clone());
                (TurnEnd::Failed, message)
            }
            Err(Stop::Failed(reply)) => (TurnEnd::Failed, reply),
            Ok(()) => (TurnEnd::Succeeded, self.reply),
        };
        match end {
            TurnEnd::Succeeded => {
                state.samples.succeeded += 1;
                self.shared.update_task(self.task.id, TaskState::Completed, Some(&reply));
            }
            TurnEnd::Failed => self.shared.update_task(self.task.id, TaskState::Active, Some(&reply)),
            TurnEnd::Cancelled => state.samples.cancelled += 1,
        }
        if !self.cancel.is_cancelled() {
            state.turn = None;
            state.set_assistant(idle);
        }
        drop(state);
        TurnResult { turn_id: self.id, task_id: self.task.id, end, reply, outcomes: self.outcomes, steps: self.decisions }
    }

    async fn rounds(&mut self) -> Step<()> {
        while self.steps < self.shared.config.max_steps {
            let started = monotonic_ms();
            match self.round(started).await? {
                Round::Done => return Ok(()),
                Round::Step => self.steps += 1,
                Round::Waited => self.waited_ms += monotonic_ms() - started,
            }
            self.rounds += 1;
        }
        failed(STEP_LIMIT_REPLY)
    }

    async fn round(&mut self, started_ms: f64) -> Step<Round> {
        self.show(AssistantState::Thinking { label: if self.rounds == 0 { "Observing" } else { "Checking" }.into() })?;
        let frame = self.observe().await?;
        let early = Early::new(&self.cancel);
        let (decision, latency_ms) = self.decide(&frame, &early).await?;
        let decision = &decision;

        let planned = || decision.actions.iter().take_while(|a| a.kind != Kind::Finish);
        let waiting = planned().next().is_some() && planned().all(|a| a.kind == Kind::Wait);
        if waiting && (self.wait_spent || self.wait_left_ms(started_ms) < MIN_WAIT_MS as f64) {
            return failed(STILL_WAITING_REPLY);
        }
        self.present(decision, latency_ms, &frame, &early)?;
        let (streamed, drawn) = early.finish().await;
        self.first_action_seen |= streamed.is_some();

        if decision.actions.iter().all(|a| a.kind == Kind::Finish) {
            return self.nothing_to_do(decision, &frame, started_ms).await;
        }
        let acted = self.act(decision, &frame, streamed, drawn, waiting.then_some(started_ms)).await?;
        self.live()?;
        // An answer that broke off between two actions did so on a new look.
        if acted.used_desktop && self.result.is_none() {
            self.verify(waiting.then_some(started_ms)).await?;
        }
        let round = if waiting { Round::Waited } else { Round::Step };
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
        Ok(if acted.complete && decision.done && !decision.needs_verification { Round::Done } else { round })
    }

    // Looking and deciding

    async fn observe(&mut self) -> Step<ScreenFrame> {
        if let Some(result) = self.result.take() {
            return Ok(result);
        }
        let shared = &self.shared;
        let mut recent = None;
        if self.rounds == 0 {
            let max_age_ms = millis(shared.config.max_first_frame_age);
            recent = shared.screen.latest_frame().await.ok().filter(|frame| monotonic_ms() - frame.monotonic_ms < max_age_ms);
        }
        self.live()?;
        let frame = match recent {
            Some(frame) => frame,
            None => match shared.screen.fresh_frame().await {
                Ok(frame) => frame,
                Err(error) => return Err(Stop::Error(format!("Screen capture failed: {error}"))),
            },
        };
        self.live()?;
        Ok(frame)
    }

    async fn decide(&mut self, frame: &ScreenFrame, early: &Early) -> Step<(ModelDecision, f64)> {
        let direct = super::direct::decide(&self.instruction, self.rounds, frame);
        self.target = direct.as_ref().and_then(|direct| direct.target.clone());
        if let Some(direct) = direct {
            return Ok((direct.decision, 0.0));
        }
        let context = self.context(frame);
        let provider = self.shared.state().provider.clone();
        let started = monotonic_ms();
        let result = provider.decide(&context, &|chunk| self.receive(chunk, frame, early), &self.cancel).await;
        self.live()?;
        match result {
            Ok(decision) => {
                self.shared.state().count_usage(decision.usage);
                Ok((decision, monotonic_ms() - started))
            }
            Err(ProviderError::Cancelled) => Err(Stop::Cancelled),
            Err(ProviderError::UserFacing(message)) => Err(Stop::Error(message)),
            Err(ProviderError::Other(message)) => Err(Stop::Error(format!("Model error: {message}"))),
        }
    }

    fn context(&mut self, frame: &ScreenFrame) -> TurnContext {
        let (shared, task) = (&self.shared, &self.task);
        let notes = shared.remember(shared.memory.render_context(task.id, &self.instruction));
        let observed = if self.rounds == 0 { shared.observed_context(frame) } else { None };
        let memory_context = [notes, observed].into_iter().flatten().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n\n");
        let previous_bounds = self.display_bounds.replace(frame.display.bounds);
        TurnContext {
            turn_id: self.id.clone(),
            task_id: task.id,
            task_title: task.title.clone(),
            user_instruction: self.instruction.clone(),
            frame: frame.clone(),
            recent_history: shared.remember(shared.memory.recent_history(task.id, HISTORY_IN_CONTEXT)).unwrap_or_default(),
            memory_context,
            previous_outcomes: self.outcomes.clone(),
            step_index: self.rounds,
            max_steps: shared.config.max_steps + (self.rounds - self.steps),
            ms_since_last_action: self.last_action_ms.map(|last| (frame.monotonic_ms - last).max(0.0)),
            display_changed_since_last_step: previous_bounds.is_some_and(|bounds| bounds != frame.display.bounds),
        }
    }

    /// Takes a finished part of a decision that is still being written.
    fn receive(&self, chunk: DecisionChunk, frame: &ScreenFrame, early: &Early) {
        let mut slot = early.lock();
        match chunk {
            DecisionChunk::StatusLabel(label) if slot.action.is_none() && !label.is_empty() => {
                let _ = self.show(AssistantState::Thinking { label });
            }
            DecisionChunk::StatusLabel(_) => {}
            DecisionChunk::Annotation(annotation) => {
                slot.annotations.push(annotation);
                let _ = self.emit(drawing(&slot.annotations, frame));
            }
            DecisionChunk::Action { action, index } => {
                if index == 0 && slot.action.is_none() && self.may_start_early(&action, frame) {
                    slot.action = self.start_early(action, frame, early.cancel.child_token());
                }
            }
        }
    }

    /// Only a harmless or reversible action may start before the whole decision is known.
    fn may_start_early(&self, action: &DesktopAction, frame: &ScreenFrame) -> bool {
        let seen = Fingerprint::new(action, frame, &self.shared.safety.home);
        !matches!(action.kind, Kind::Finish | Kind::Wait | Kind::Annotate | Kind::ClearAnnotations)
            && self.repeats.objection(action, &seen, frame, self.shared.config.max_hash_delta).is_none()
            && matches!(self.assess(action, frame).tier, RiskTier::Safe | RiskTier::Reversible)
            && self.user_quiet_left().is_zero()
    }

    fn start_early(
        &self,
        action: DesktopAction,
        frame: &ScreenFrame,
        cancel: CancellationToken,
    ) -> Option<JoinHandle<Performed>> {
        self.announce(&action, frame, action.kind.as_str()).ok()?;
        let (shared, frame) = (self.shared.clone(), frame.clone());
        let lead = Lead {
            approach: action.kind.uses_coordinates() && action.primary_point().is_some(),
            check_frame: needs_same_screen(action.kind),
            target: None,
            keeps_field: false,
        };
        Some(tokio::spawn(async move { shared.perform(&action, &frame, lead, &cancel).await }))
    }

    /// Shows, says and remembers what the decision holds besides actions.
    fn present(&mut self, decision: &ModelDecision, latency_ms: f64, frame: &ScreenFrame, early: &Early) -> Step<()> {
        self.emit(TurnEvent::ModelDecision { decision: decision.clone(), latency_ms })?;
        self.decisions += 1;
        let memory = &self.shared.memory;
        if let Some(title) = decision.task_title.as_deref().filter(|title| !title.is_empty()) {
            self.shared.remember(memory.update_task(self.task.id, Some(title), None, None));
            if let Some(task) = &mut self.shared.state().task {
                task.title = title.to_owned();
            }
        }
        for update in &decision.memory_updates {
            let scope = match update.scope.to_lowercase().as_str() {
                "preference" | "preferences" => MemoryScope::Preference,
                "global" | "permanent" => MemoryScope::Global,
                _ => MemoryScope::Task(self.task.id),
            };
            self.shared.remember(memory.upsert_note(scope, &update.key, &update.value));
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
            self.shared.remember(memory.append_history(self.task.id, "assistant", &self.reply));
            trace::mark(Stage::ReplyShown);
            self.emit(TurnEvent::SpokenOutput(self.reply.clone()))?;
        }
        Ok(())
    }

    /// A decision without actions: an answer, a drawing, or a request to look again.
    async fn nothing_to_do(&mut self, decision: &ModelDecision, frame: &ScreenFrame, started_ms: f64) -> Step<Round> {
        if (decision.done && !decision.needs_verification) || !decision.annotations.is_empty() {
            return Ok(Round::Done);
        }
        let reply_or =
            |fallback: &str| if decision.spoken_reply.is_empty() { fallback.to_owned() } else { decision.spoken_reply.clone() };
        if !decision.needs_verification {
            return failed(reply_or(UNVERIFIED_REPLY));
        }
        let config = &self.shared.config;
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
        if !progress && self.is_last_step() {
            return failed(reply_or(STEP_LIMIT_REPLY));
        }
        let pause =
            if progress { config.settle.max(config.progress_poll).min(self.wait_left(started_ms)) } else { config.settle };
        self.show(AssistantState::Verifying)?;
        self.sleep(pause).await?;
        Ok(if progress { Round::Waited } else { Round::Step })
    }

    // Acting

    /// Runs the decision's actions until one fails, changes what the next ones rely on, or the
    /// screen is no longer the one the model saw. `waiting_since` is set in a round that only waits.
    async fn act(
        &mut self,
        decision: &ModelDecision,
        frame: &ScreenFrame,
        mut streamed: Option<Performed>,
        mut drawn: Vec<ScreenAnnotation>,
        waiting_since: Option<f64>,
    ) -> Step<Acted> {
        let mut acted = Acted::default();
        let mut last_kind = None;
        // The screen that the next action is judged on. For one that follows on another it is a new one.
        let (seen, mut frame) = (frame, frame.clone());
        let mut footing = Footing::Seen;
        for (index, action) in decision.actions.iter().enumerate() {
            self.live()?;
            if action.kind == Kind::Finish {
                break;
            }
            let mut action = action.clone();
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
            let fingerprint = Fingerprint::new(&action, &frame, &self.shared.safety.home);
            let performed = match streamed.take() {
                Some(performed) => performed,
                None => {
                    if let Some(objection) =
                        self.repeats.objection(&action, &fingerprint, &frame, self.shared.config.max_hash_delta)
                    {
                        self.outcomes.push(ActionOutcome::failure(&action, objection));
                        acted.duplicate = true;
                        return Ok(acted);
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
                    self.dispatch(&action, &frame, &decision.status_label, footing).await?
                }
            };
            self.live()?;
            if !self.accept(performed)? {
                return Ok(acted);
            }
            self.repeats.record(&action, fingerprint, &frame);
            self.shared.state().observer.screen_changed();
            acted.did_something = true;
            acted.used_desktop = true;
            if action.kind != Kind::Wait {
                self.last_action_ms = Some(monotonic_ms());
            }
            last_kind = Some(action.kind);
            let rest = &decision.actions[index + 1..];
            if rest.first().is_some_and(|next| join::can_follow(&action, next)) {
                let now = self.look_between().await?;
                let step = join::Step { action: &action, on: &frame };
                let objection = match &now {
                    Ok(now) => join::objection(seen, step, &rest[0], now, &self.shared.config),
                    Err(reason) => Some(reason.clone()),
                };
                match (objection, now) {
                    (None, Ok(now)) => (frame, footing) = (now, Footing::Joined),
                    (objection, now) => {
                        self.defer_rest(&action, rest, objection.as_deref());
                        self.result = now.ok();
                        return Ok(acted);
                    }
                }
            } else if self.defer_rest(&action, rest, None) {
                return Ok(acted);
            } else {
                footing = Footing::Seen;
            }
        }
        if decision.is_cut {
            // Kept for the model, which cannot know that a part of its answer was not carried out.
            let cut = DesktopAction::new(Kind::Finish);
            self.outcomes.push(ActionOutcome::failure(&cut, NOT_UNDERSTOOD));
            return Ok(acted);
        }
        // A wait cut short by the budget proves nothing about what it waited for.
        acted.complete = !(waiting_since.is_some() && self.wait_spent);
        Ok(acted)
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

    /// Checks one action against the screen, the safety rules and the user, then runs it.
    async fn dispatch(&mut self, action: &DesktopAction, frame: &ScreenFrame, status: &str, footing: Footing) -> Step<Performed> {
        if action.kind != Kind::Wait {
            self.sleep(self.user_quiet_left()).await?;
        }
        let age_ms = monotonic_ms() - frame.monotonic_ms;
        if footing == Footing::Drawing {
            // The strokes before this one changed the picture, so only the window is compared.
            if let Ok(now) = self.shared.screen.latest_frame().await {
                let (was, is) = (&frame.frontmost_app_id, &now.frontmost_app_id);
                if !was.is_empty() && !is.is_empty() && was != is {
                    self.shared.count_stale(frame.sequence, now.sequence, "Frontmost app changed during drawing");
                    return Ok(ActionOutcome::stale(action, "Skipped stale stroke: frontmost app changed").into());
                }
            }
        } else if footing == Footing::Seen
            && needs_same_screen(action.kind)
            // A frame this young was taken for this very action, and there is another check after the
            // pointer's way.
            && !(action.kind.uses_coordinates() && age_ms < millis(self.shared.config.max_first_frame_age))
            && let Err(stale) = self.shared.check_frame(frame, self.target.as_ref(), false).await
        {
            return Ok(Performed::stale(action, stale));
        }
        self.live()?;

        let assessment = self.assess(action, frame);
        let risky = assessment.tier == RiskTier::Consequential;
        let refused = |detail: String| ActionOutcome::failure(action, detail);
        if assessment.tier == RiskTier::Forbidden {
            self.record_outcome(refused(format!("Blocked: {}", assessment.reason)))?;
            return failed("Controlling this app is not allowed.");
        }
        if risky && self.shared.safety.confirm_consequential && !self.confirm(action, frame, assessment.reason).await? {
            self.record_outcome(refused("Denied by user".into()))?;
            return failed("Action denied.");
        }

        self.announce(action, frame, status)?;
        self.first_action_seen = true;
        let aims = action.kind.uses_coordinates() && footing != Footing::Drawing;
        // The pointer's way there and the user's answer take time, so the screen is checked again.
        let approach = aims && action.primary_point().is_some();
        let keeps_field = footing == Footing::Joined && !aims;
        let lead = Lead { approach, check_frame: aims || risky, target: self.target.clone(), keeps_field };
        Ok(self.shared.perform(action, frame, lead, &self.cancel).await)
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
        let harmless =
            matches!(outcome.kind, Kind::OpenApp | Kind::FocusApp | Kind::Move | Kind::Scroll) || outcome.safe_to_replan;
        if outcome.skipped_due_to_stale_frame || (harmless && !self.is_last_step()) {
            return Ok(false);
        }
        failed("Could not complete the action. Check window focus and permissions.")
    }

    /// After an action that can change the screen, input planned for the old screen has to wait for
    /// a new look. Strokes of one drawing go on without one.
    /// `objection` tells why the next one could not follow all the same.
    fn defer_rest(&mut self, action: &DesktopAction, rest: &[DesktopAction], objection: Option<&str>) -> bool {
        let draws_on = action.kind == Kind::DrawPath && rest.first().is_some_and(|next| next.kind == Kind::DrawPath);
        if draws_on || action.kind == Kind::SystemNotify {
            return false;
        }
        let depends = |kind| needs_same_screen(kind) || matches!(kind, Kind::OpenApp | Kind::FocusApp);
        let before = self.outcomes.len();
        let because = objection.map(|reason| format!(": {reason}")).unwrap_or_default();
        self.outcomes.extend(rest.iter().filter(|next| depends(next.kind)).map(|next| {
            ActionOutcome::stale(next, format!("Deferred pending fresh observation after {}{because}", action.kind.as_str()))
        }));
        self.outcomes.len() > before
    }

    async fn confirm(&self, action: &DesktopAction, frame: &ScreenFrame, risk_reason: String) -> Step<bool> {
        let pending =
            PendingConfirmation { id: new_id(), action: action.clone(), risk_reason, target_app: frame.frontmost_app.clone() };
        let (sender, answer) = oneshot::channel();
        self.with_state(|state| {
            state.confirmation = Some((pending.clone(), sender));
            state.set_assistant(AssistantState::AwaitingConfirmation(pending.clone()));
            state.emit(TurnEvent::ConfirmationRequired(pending));
        })?;
        match self.cancel.run_until_cancelled(answer).await {
            Some(Ok(approved)) => self.live().map(|()| approved),
            _ => Err(Stop::Cancelled),
        }
    }

    /// The screen after an action, for the next one of the same answer. The application gets as much time
    /// to answer as before every look at a result.
    async fn look_between(&self) -> Step<Result<ScreenFrame, String>> {
        self.sleep(self.shared.config.settle).await?;
        let now = self.shared.screen.fresh_frame().await;
        self.live()?;
        Ok(now.map_err(|error| error.to_string()))
    }

    /// Captures the result, so that a turn cannot succeed when nobody can see what happened.
    async fn verify(&mut self, waiting_since: Option<f64>) -> Step<()> {
        self.show(AssistantState::Verifying)?;
        let started = monotonic_ms();
        let settle = self.shared.config.settle;
        self.sleep(waiting_since.map_or(settle, |since| settle.min(self.wait_left(since)))).await?;
        let seen = self.shared.screen.fresh_frame().await;
        self.live()?;
        let Ok(seen) = seen else { return failed("Could not verify the result.") };
        self.result = Some(seen);
        trace::mark_since(Stage::ScreenSettled, started);
        self.shared.state().samples.action_to_verification.push(monotonic_ms() - started);
        Ok(())
    }

    // Helpers

    fn live(&self) -> Step<()> {
        if self.cancel.is_cancelled() { Err(Stop::Cancelled) } else { Ok(()) }
    }

    /// Changes the shared state, unless the turn was cancelled. Cancelling takes the same lock, so
    /// listeners never hear from a turn after its interruption.
    fn with_state(&self, change: impl FnOnce(&mut State)) -> Step<()> {
        let mut state = self.shared.state();
        self.live()?;
        change(&mut state);
        Ok(())
    }

    fn emit(&self, event: TurnEvent) -> Step<()> {
        self.with_state(|state| state.emit(event))
    }

    fn show(&self, assistant: AssistantState) -> Step<()> {
        self.with_state(|state| state.set_assistant(assistant))
    }

    fn announce(&self, action: &DesktopAction, frame: &ScreenFrame, status: &str) -> Step<()> {
        let label = if action.reason.is_empty() { status } else { &action.reason }.to_owned();
        self.with_state(|state| {
            if !self.first_action_seen {
                state.samples.intent_to_first_action.push(monotonic_ms() - self.started_ms);
            }
            state.set_assistant(AssistantState::Acting { label });
            state.emit(TurnEvent::ActionStarted { action: action.clone(), screen_point: preview_point(action, frame) });
        })
    }

    fn record_outcome(&mut self, outcome: ActionOutcome) -> Step<()> {
        self.outcomes.push(outcome.clone());
        self.emit(TurnEvent::ActionCompleted(outcome))
    }

    async fn sleep(&self, duration: Duration) -> Step<()> {
        if !duration.is_zero() {
            let _ = self.cancel.run_until_cancelled(tokio::time::sleep(duration)).await;
        }
        self.live()
    }

    fn assess(&self, action: &DesktopAction, frame: &ScreenFrame) -> crate::safety::SafetyAssessment {
        let target =
            Target { app_name: &frame.frontmost_app, app_id: &frame.frontmost_app_id, window_title: &frame.window_title };
        let started = monotonic_ms();
        let assessment = self.shared.safety.assess(action, target, &self.instruction);
        trace::mark_since(Stage::SafetyChecked, started);
        assessment
    }

    fn user_quiet_left(&self) -> Duration {
        let Some(last) = self.shared.state().last_user_input_ms else { return Duration::ZERO };
        from_millis(millis(self.shared.config.user_quiet) - (monotonic_ms() - last))
    }

    /// Whether this picture was taken so soon after the last action that its effect may be missing.
    fn awaits_effect(&self, seen: &ScreenFrame) -> bool {
        self.last_action_ms.is_some_and(|last| seen.monotonic_ms - last < EFFECT_MS)
    }

    /// What is left of the time for waiting, in a round that began at `started_ms`.
    fn wait_left_ms(&self, started_ms: f64) -> f64 {
        millis(self.shared.config.max_wait) - self.waited_ms - (monotonic_ms() - started_ms)
    }

    fn wait_left(&self, started_ms: f64) -> Duration {
        from_millis(self.wait_left_ms(started_ms))
    }

    fn is_last_step(&self) -> bool {
        self.steps + 1 >= self.shared.config.max_steps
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
}

/// What already happened while the model was still writing its decision: drawings shown and at most
/// one action started. Dropping it stops that action.
struct Early {
    cancel: CancellationToken,
    slot: Mutex<Slot>,
}

#[derive(Default)]
struct Slot {
    annotations: Vec<ScreenAnnotation>,
    action: Option<JoinHandle<Performed>>,
}

impl Early {
    fn new(turn: &CancellationToken) -> Self {
        Self { cancel: turn.child_token(), slot: Mutex::default() }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Slot> {
        self.slot.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The result of the started action, once it has one, and everything drawn.
    async fn finish(self) -> (Option<Performed>, Vec<ScreenAnnotation>) {
        let Slot { annotations, action } = std::mem::take(&mut *self.lock());
        let performed = match action {
            Some(action) => match action.await {
                Ok(performed) => Some(performed),
                Err(failure) => std::panic::resume_unwind(failure.into_panic()),
            },
            None => None,
        };
        (performed, annotations)
    }
}

impl Drop for Early {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl Shared {
    /// The task an instruction belongs to: the current one, the last unfinished one when the user
    /// asks to go on, or a new one.
    fn task_for(&self, instruction: &str) -> TaskRecord {
        let mut state = self.state();
        let lower = instruction.to_lowercase();
        let goes_on = ["continu", "resum", "retom"].iter().any(|word| lower.contains(word));
        let known = state
            .task
            .clone()
            .or_else(|| goes_on.then(|| self.remember(self.memory.latest_resumable_task()).flatten()).flatten());
        let task = match known {
            Some(task) => {
                self.update_task(task.id, TaskState::Active, None);
                task
            }
            None => {
                let title: String = instruction.chars().take(64).collect();
                self.remember(self.memory.create_task(&title, TaskState::Active, "")).unwrap_or(TaskRecord {
                    id: 0,
                    title,
                    state: TaskState::Active,
                    summary: String::new(),
                    updated_at: unix_seconds(),
                })
            }
        };
        state.task = Some(task.clone());
        task
    }
}
