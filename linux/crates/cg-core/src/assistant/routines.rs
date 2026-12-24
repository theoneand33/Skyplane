//! Teaching a routine step by step. The engine does it again when the user says its name, or when the model
//! needs it.

use super::watching::is_ending;
use super::{Actor, spoken};
use crate::engine::{TurnEnd, TurnResult, adds_nothing, goes_on};
use crate::memory::MemoryError;
use crate::models::ActionOutcome;
use crate::routines::{self, Request, Routine, Step};

/// The routine that the user is teaching. It outlasts the turns, the microphone and the sharing.
#[derive(Default)]
pub(super) struct Lesson {
    name: Option<String>,
    steps: Vec<Step>,
    /// The last instruction, if it did not get finished, and what Skyplane said to that. It says nothing if the user
    /// stopped it.
    unfinished: Option<(Step, Option<String>)>,
}

impl Actor {
    /// Does what `text` asks about a lesson. False if it is something else.
    pub(super) fn is_about_teaching(&mut self, text: &str) -> bool {
        let Some(request) = routines::parse(text) else { return false };
        let answer = match request {
            Request::Teach(name) => self.teach(name),
            Request::Save(name) => self.save_routine(name),
            Request::Discard if self.lesson.take().is_some() => "Canceled the routine.".into(),
            Request::Discard => "No routine is being taught.".into(),
        };
        self.rest();
        self.notify(&answer);
        true
    }

    fn teach(&mut self, name: Option<String>) -> String {
        if self.lesson.is_some() {
            return "You are already teaching a routine. Save or cancel it first.".into();
        }
        if let Some(objection) = name.as_deref().and_then(objection) {
            return objection;
        }
        // The steps are taught without what was talked about before, because they are done again without it too.
        // Without its memory the assistant goes on with the task it had.
        let _ = self.engine.start_new_task(name.as_deref().unwrap_or("New routine"));
        self.look_for_unfinished();
        self.lesson = Some(Lesson { name, ..Lesson::default() });
        "Teach me one step at a time. Then say “save the routine as” and a name, or “cancel the routine”.".into()
    }

    fn save_routine(&mut self, name: Option<String>) -> String {
        let Some(lesson) = &mut self.lesson else {
            return "Nothing to save yet. Say “teach a routine” first, then do its steps.".into();
        };
        if lesson.steps.is_empty() {
            return "No step has worked yet. Do the steps first, then save the routine.".into();
        }
        // Speaking stops a step, also to ask for this. The user has to know that it would be missing.
        if let Some((step, said @ None)) = &mut lesson.unfinished {
            *said = Some(String::new());
            return format!("“{}” was stopped. Say “continue” to finish it, or save again without it.", step.instruction);
        }
        let Some(name) = name.or_else(|| lesson.name.clone()) else {
            return "Say “save the routine as” and a name.".into();
        };
        if let Some(objection) = objection(&name) {
            return objection;
        }
        let routine = Routine { name, steps: lesson.steps.clone() };
        if routine.steps.iter().any(|step| routines::called(&step.instruction, std::slice::from_ref(&routine)).is_some()) {
            return format!("“{}” is one of its own steps. Choose another name.", routine.name);
        }
        match routine.save(&self.memory) {
            Ok(was_there) => {
                self.lesson = None;
                let done = if was_there { "Replaced" } else { "Saved" };
                format!("{done} “{}” with {}. Say its name to run it.", routine.name, count(routine.steps.len()))
            }
            Err(error @ MemoryError::SecretRejected(_)) => error.to_string(),
            Err(error) => format!("The routine could not be saved: {error}"),
        }
    }

    /// Keeps an instruction that worked as a step of the routine that is being taught.
    pub(super) fn learn(&mut self, instruction: &str, result: &TurnResult) {
        let Some(lesson) = &mut self.lesson else { return };
        let step = lesson.whole(instruction, &result.outcomes);
        if result.end != TurnEnd::Succeeded {
            lesson.unfinished = Some((step, Some(result.reply.clone())));
            return;
        }
        lesson.steps.push(step);
        let learned = format!("Learned step {}. Go on, or save the routine.", lesson.steps.len());
        self.notify(&learned);
    }

    /// Keeps an instruction that was stopped, in case the user goes on with it.
    pub(super) fn learn_later(&mut self, instruction: &str) {
        if let Some(lesson) = &mut self.lesson {
            lesson.unfinished = Some((lesson.whole(instruction, &[]), None));
        }
    }
}

impl Lesson {
    /// The step that `instruction` is, or that it goes on with.
    fn whole(&mut self, instruction: &str, outcomes: &[ActionOutcome]) -> Step {
        let step = Step::new(instruction, outcomes);
        // "Continue" or the answer to a question means nothing without the instruction before it.
        match self.unfinished.take() {
            Some((before, _)) if goes_on(instruction) => before.and((!adds_nothing(instruction)).then_some(instruction), step),
            Some((before, Some(said))) if said.trim_end().ends_with('?') => before.and(Some(instruction), step),
            _ => step,
        }
    }
}

fn objection(name: &str) -> Option<String> {
    let is_free = routines::is_free(name) && !goes_on(name) && spoken::command(name).is_none() && !is_ending(name);
    (!is_free).then(|| format!("A routine cannot be called “{name}”. Choose another name."))
}

fn count(steps: usize) -> String {
    if steps == 1 { "1 step".into() } else { format!("{steps} steps") }
}
