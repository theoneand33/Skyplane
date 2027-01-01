//! Does a saved routine again, as one action of a turn.
//!
//! Each step is a turn of its own within the running one: it looks at the screen, lets the model judge it, and
//! passes every check that an instruction does. Only a step that just opens something needs no model, since it fits any
//! screen; it is done once what it opened is in front. The first step that does not work ends the whole turn, so that
//! nothing rests on it and no earlier step is done twice.

use super::{Step, Stop, Turn};
use crate::engine::Fault;
use crate::engine::HeadStart;
use crate::engine::dry_run::Played;
use crate::engine::hand::Hand;
use crate::engine::record::Record;
use crate::engine::undo;
use crate::memory::{TaskRecord, TaskState};
use crate::models::{ActionOutcome, DesktopAction, ScreenFrame};
use crate::routines::{self, Routine};
use crate::text::fold_words;
use std::future::Future;
use std::pin::Pin;

/// A step of a routine that is being done again.
pub(in crate::engine) struct Taught {
    pub routine: String,
    /// From 1.
    pub step: usize,
    pub steps: usize,
    pub instruction: String,
    /// The labels of the actions that did it when the user taught it.
    pub actions: Vec<String>,
    /// The routines that this is a part of. None of them may run within itself.
    pub within: Vec<String>,
}

impl Taught {
    pub fn place(&self) -> String {
        format!("{}: step {} of {}", self.routine, self.step, self.steps)
    }
}

impl Stop {
    fn at(self, step: &Taught) -> Self {
        let place = format!("“{}” stopped at step {} of {}.", step.routine, step.step, step.steps);
        let tell = |why: String| format!("{place} {why}");
        match self {
            Self::Cancelled => Self::Cancelled,
            Self::Error(why) => Self::Error(tell(why)),
            Self::Fault(fault) => {
                Self::Fault(Fault { place: Some(tell(fault.place.unwrap_or_default()).trim_end().to_owned()), ..fault })
            }
            Self::Failed(why) => Self::Failed(tell(why)),
            Self::Refused(why) => Self::Refused(tell(why)),
        }
    }
}

impl Turn {
    /// The routines that may run now.
    pub(super) fn routines(&self) -> Vec<Routine> {
        self.hand.shared.routines(self.taught.as_ref().map_or(&[], |taught| &taught.within))
    }

    /// Does all steps of the routine that `action` names. An outcome that is no success means that there is none.
    /// A routine can hold another one, so this is boxed.
    pub(super) fn run_routine<'t>(
        &'t mut self,
        action: &'t DesktopAction,
        frame: &'t ScreenFrame,
        status: &'t str,
    ) -> Pin<Box<dyn Future<Output = Step<ActionOutcome>> + Send + 't>> {
        Box::pin(async move {
            let name = fold_words(action.text.as_deref().unwrap_or_default());
            let Some(routine) = self.routines().into_iter().find(|routine| fold_words(&routine.name) == name) else {
                return Ok(ActionOutcome::failure(action, "There is no such routine, or it is running already"));
            };
            self.hand.announce(action, frame, status)?;
            // What the user asks for in a step allows it, such as sending a message, if they asked for this routine.
            // If the model chose it, nothing does: a "send" in what they said now can mean another message.
            let is_asked_for = routines::called(&self.hand.instruction, std::slice::from_ref(&routine)).is_some();
            let mut within = self.taught.as_ref().map(|taught| taught.within.clone()).unwrap_or_default();
            within.push(name);
            let task = self.hand.shared.routine_task(&routine);
            let steps = routine.steps.len();
            let (mut played, mut stopped) = (Vec::new(), None);
            for (index, step) in routine.steps.iter().enumerate() {
                let allowed_by = if is_asked_for { step.instruction.clone() } else { String::new() };
                let taught = Taught {
                    routine: routine.name.clone(),
                    step: index + 1,
                    steps,
                    instruction: step.instruction.clone(),
                    actions: step.actions.clone(),
                    within: within.clone(),
                };
                let (end, record) = self.repeat(taught, allowed_by, task.clone()).await;
                played.push(Played::new(index + 1, step, record, end.is_ok()));
                if let Err(stop) = end {
                    self.leave_off(action, &routine, index);
                    stopped = Some(stop);
                    break;
                }
            }
            self.hand.shared.compare_later(&routine.name, played);
            if let Some(stop) = stopped {
                return Err(stop);
            }
            // Whatever was typed before, the cursor may be anywhere by now.
            self.typed = self.typed.take().and_then(|before| before.after(action, frame, ""));
            Ok(ActionOutcome::success(action, format!("Did all {steps} steps of {}", routine.name)))
        })
    }

    /// Tells the conversation which steps are done, so that "continue" does not begin with the first one again.
    fn leave_off(&self, action: &DesktopAction, routine: &Routine, done: usize) {
        let list = |steps: &[routines::Step]| match steps {
            [] => "none".to_owned(),
            steps => steps.iter().map(|step| step.instruction.as_str()).collect::<Vec<_>>().join(" → "),
        };
        let (before, left) = routine.steps.split_at(done);
        let note = format!("The routine “{}” stopped. Steps done: {}. Not finished: {}.", routine.name, list(before), list(left));
        let shared = &self.hand.shared;
        shared.remember(shared.memory.append_history(self.task.id, "assistant", &note));
        let outcome = ActionOutcome::failure(action, format!("Stopped after {done} of {} steps", routine.steps.len()));
        // After an interruption the progress was taken already.
        let _ = self.hand.with_state(|state| shared.step_ends(&mut state.progress, &outcome));
    }

    /// Does one step. Also returns what was done for it.
    async fn repeat(&mut self, taught: Taught, allowed_by: String, task: TaskRecord) -> (Step<()>, Record) {
        let shared = &self.hand.shared;
        shared.remember(shared.memory.append_history(task.id, "user", &taught.instruction));
        let is_undoing = undo::is_asked_for(&taught.instruction);
        let hand = Hand { instruction: allowed_by, is_undoing, ..self.hand.clone() };
        let mut part = Turn::with(hand, task, HeadStart::default(), Some(taught));
        // The application may still be busy with the step before.
        part.last_action_ms = self.last_action_ms;
        let end = part.rounds().await;
        if let Some(result) = &part.result {
            part.record.seen(result);
        }
        self.decisions += part.decisions;
        self.last_action_ms = part.last_action_ms;
        self.ended_ms = self.ended_ms.max(part.ended_ms);
        if !part.reply.is_empty() {
            self.reply = part.reply;
        }
        let end = match (end, &part.taught) {
            (Err(stop), Some(taught)) => Err(stop.at(taught)),
            (end, _) => end,
        };
        (end, part.record)
    }
}

impl crate::engine::Shared {
    /// The saved routines, without those that are running.
    pub(in crate::engine) fn routines(&self, running: &[String]) -> Vec<Routine> {
        let mut routines = self.remember(Routine::all(&self.memory)).unwrap_or_default();
        routines.retain(|routine| !running.contains(&fold_words(&routine.name)));
        routines
    }

    /// The steps have a conversation of their own, as they had when they were taught. Nobody goes on with it.
    fn routine_task(&self, routine: &Routine) -> TaskRecord {
        let state = TaskState::Completed;
        self.remember(self.memory.create_task(&routine.name, state, "")).unwrap_or_else(|| TaskRecord {
            id: 0,
            title: routine.name.clone(),
            state,
            summary: String::new(),
            updated_at: crate::clock::unix_seconds(),
        })
    }
}
