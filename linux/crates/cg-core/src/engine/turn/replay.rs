//! Does a saved routine again, as one action of a turn.
//!
//! Each step is a turn of its own within the running one: it looks at the screen, lets the model judge it, and
//! passes every check that an instruction does. The first step that does not work ends the whole turn, so that
//! nothing rests on it and no earlier step is done twice.

use super::{Step, Stop, Turn};
use crate::engine::HeadStart;
use crate::engine::hand::Hand;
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
        let tell = |why: String| format!("“{}” stopped at step {} of {}. {why}", step.routine, step.step, step.steps);
        match self {
            Self::Cancelled => Self::Cancelled,
            Self::Error(why) | Self::Unreadable(why) => Self::Error(tell(why)),
            Self::Failed(why) => Self::Failed(tell(why)),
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
            // If the model chose it, only what they said now does.
            let is_asked_for = routines::called(&self.hand.instruction, std::slice::from_ref(&routine)).is_some();
            let mut within = self.taught.as_ref().map(|taught| taught.within.clone()).unwrap_or_default();
            within.push(name);
            let task = self.hand.shared.routine_task(&routine);
            let steps = routine.steps.len();
            for (index, step) in routine.steps.into_iter().enumerate() {
                let allowed_by = if is_asked_for { &step.instruction } else { &self.hand.instruction }.clone();
                let taught = Taught {
                    routine: routine.name.clone(),
                    step: index + 1,
                    steps,
                    instruction: step.instruction,
                    actions: step.actions,
                    within: within.clone(),
                };
                self.repeat(taught, allowed_by, task.clone()).await?;
            }
            // Whatever was typed before, the cursor may be anywhere by now.
            self.typed = self.typed.take().and_then(|before| before.after(action, frame, ""));
            Ok(ActionOutcome::success(action, format!("Did all {steps} steps of {}", routine.name)))
        })
    }

    async fn repeat(&mut self, taught: Taught, allowed_by: String, task: TaskRecord) -> Step<()> {
        let shared = &self.hand.shared;
        shared.remember(shared.memory.append_history(task.id, "user", &taught.instruction));
        let hand = Hand { instruction: allowed_by, ..self.hand.clone() };
        let mut part = Turn::with(hand, task, HeadStart::default(), Some(taught));
        let end = part.rounds().await;
        self.decisions += part.decisions;
        self.last_action_ms = part.last_action_ms.or(self.last_action_ms);
        self.ended_ms = self.ended_ms.max(part.ended_ms);
        if !part.reply.is_empty() {
            self.reply = part.reply;
        }
        match (end, &part.taught) {
            (Err(stop), Some(taught)) => Err(stop.at(taught)),
            (end, _) => end,
        }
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
