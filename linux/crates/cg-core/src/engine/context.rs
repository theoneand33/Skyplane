//! What the model is told with a picture of the screen, and which task it is for.

use super::progress::{goes_on, render};
use super::turn::Taught;
use super::{Shared, State};
use crate::clock::{monotonic_ms, unix_seconds};
use crate::memory::{TaskRecord, TaskState, Unfinished};
use crate::models::{ActionOutcome, ConversationMessage, MAX_SUMMARY_CHARS, ScreenFrame, TurnContext};
use crate::ports::LiveScreen;
use crate::routines::Routine;
use crate::vocabulary::{self, Word};

pub(super) const HISTORY_IN_CONTEXT: usize = 10;
const ROUTINES_IN_CONTEXT: usize = 12;
const WORDS_IN_CONTEXT: usize = 50;
const MAX_OUTLINE: usize = 200;
/// A tool that keeps one conversation has also seen the answers that were thrown away.
const UNUSED_ANSWER: &str = "An answer that you may have given just before this, while the user was still speaking, was not used. \
                             None of its actions were done.";

/// What one question to the model is about, apart from the picture.
pub(super) struct Asked<'a> {
    pub turn_id: String,
    pub task: &'a TaskRecord,
    pub instruction: &'a str,
    pub taught: Option<&'a Taught>,
    /// What the user wants to go on with.
    pub left: Option<&'a Unfinished>,
    pub history: Vec<ConversationMessage>,
    /// What this turn did so far.
    pub outcomes: Vec<ActionOutcome>,
    pub last_action_ms: Option<f64>,
    pub step_index: usize,
    pub max_steps: usize,
    pub display_changed: bool,
    /// The model asked for it.
    pub needs_picture: bool,
    /// The screen that the last action was done on.
    pub acted_on: Option<&'a ScreenFrame>,
}

impl Shared {
    pub(super) fn context(&self, asked: Asked<'_>, frame: &ScreenFrame) -> TurnContext {
        let Asked {
            turn_id,
            task,
            instruction,
            taught,
            left,
            history,
            outcomes,
            last_action_ms,
            step_index,
            max_steps,
            display_changed,
            needs_picture,
            acted_on,
        } = asked;
        let notes = self.remember(self.memory.render_context(task.id, instruction));
        let observed = if step_index == 0 { self.observed_context(frame) } else { None };
        let unused = std::mem::take(&mut self.state().has_unused_answer).then(|| UNUSED_ANSWER.to_owned());
        let undo = self.undo_note(instruction);
        let watched = self.watches_note();
        let taught_note = taught.map(replay_note);
        let routines = self.routines_note(taught);
        let memory_context = [taught_note, routines, watched, self.words_note(), notes, left.map(render), undo, observed, unused]
            .into_iter()
            .flatten()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        // The first word of an answer takes about twice as long with a picture. It is needed if the summary does not
        // tell what the last action did, and to see whether the screen is right for a routine.
        let tells_effect = acted_on.is_none_or(|before| before.ax_summary != frame.ax_summary);
        let is_whole = frame.ax_summary.chars().count() <= MAX_SUMMARY_CHARS;
        let leaves_out_picture = frame.is_described && is_whole && !needs_picture && tells_effect && taught.is_none();
        TurnContext {
            turn_id,
            task_id: task.id,
            task_title: task.title.clone(),
            user_instruction: instruction.to_owned(),
            frame: frame.clone(),
            recent_history: history,
            memory_context,
            previous_outcomes: outcomes,
            step_index,
            max_steps,
            ms_since_last_action: last_action_ms.map(|last| (frame.monotonic_ms - last).max(0.0)),
            display_changed_since_last_step: display_changed,
            leaves_out_picture,
            live: Some(LiveScreen(self.screen.clone())),
        }
    }

    /// The routines that the model may run.
    fn routines_note(&self, taught: Option<&Taught>) -> Option<String> {
        let routines = self.routines(taught.map_or(&[], |taught| &taught.within));
        let line = |routine: &Routine| {
            let outline: String = routine.outline().chars().take(MAX_OUTLINE).collect();
            format!("- {}: {outline}", routine.name)
        };
        let lines: Vec<_> = routines.iter().take(ROUTINES_IN_CONTEXT).map(line).collect();
        (!lines.is_empty()).then(|| format!("[Saved Routines]\n{}", lines.join("\n")))
    }

    /// The words that speech recognition may have got wrong in the instruction.
    fn words_note(&self) -> Option<String> {
        let words = self.remember(vocabulary::all(&self.memory))?;
        let line = |Word { text, heard }: &Word| match &heard[..] {
            [] => format!("- {text}"),
            heard => format!("- {text} (heard as: {})", heard.join(", ")),
        };
        let lines: Vec<_> = words.iter().take(WORDS_IN_CONTEXT).map(line).collect();
        (!lines.is_empty()).then(|| format!("[Personal Vocabulary]\n{}", lines.join("\n")))
    }

    /// The conversation as it will be once `instruction` is a part of it.
    pub(super) fn history_with(&self, task: &TaskRecord, instruction: &str) -> Vec<ConversationMessage> {
        let mut history = self.remember(self.memory.recent_history(task.id, HISTORY_IN_CONTEXT - 1)).unwrap_or_default();
        history.push(ConversationMessage { role: "user".into(), text: instruction.to_owned(), timestamp: unix_seconds() });
        history
    }

    /// The task an instruction belongs to: the current one, the last unfinished one when the user
    /// asks to go on, or a new one.
    pub(super) fn task_for(&self, instruction: &str) -> TaskRecord {
        let mut state = self.state();
        let task = match self.known_task(&state, instruction) {
            Some(task) => {
                self.update_task(task.id, TaskState::Active, None);
                task
            }
            None => {
                let task = new_task(instruction);
                self.remember(self.memory.create_task(&task.title, task.state, &task.summary)).unwrap_or(task)
            }
        };
        state.task = Some(task.clone());
        task
    }

    /// The same task, but nothing is written down yet.
    pub(super) fn expected_task(&self, instruction: &str) -> TaskRecord {
        self.known_task(&self.state(), instruction).unwrap_or_else(|| new_task(instruction))
    }

    fn known_task(&self, state: &State, instruction: &str) -> Option<TaskRecord> {
        state
            .task
            .clone()
            .or_else(|| goes_on(instruction).then(|| self.remember(self.memory.latest_resumable_task()).flatten()).flatten())
    }

    /// The screen at the start of an instruction, from the running stream if that is recent enough.
    pub(super) async fn current_frame(&self) -> Result<ScreenFrame, crate::ports::CaptureError> {
        let max_age_ms = super::fence::millis(self.config.max_first_frame_age);
        let went_back_ms = self.state().went_back_ms;
        let is_current = |frame: &ScreenFrame| {
            monotonic_ms() - frame.monotonic_ms < max_age_ms && went_back_ms.is_none_or(|at| frame.monotonic_ms >= at)
        };
        match self.screen.latest_frame().await.ok().filter(is_current) {
            Some(frame) => Ok(frame),
            None => self.screen.fresh_frame().await,
        }
    }
}

/// How the model is to do a step again that the user taught on another screen.
fn replay_note(taught: &Taught) -> String {
    let Taught { routine, step, steps, actions, .. } = taught;
    let how = if actions.is_empty() {
        String::new()
    } else {
        format!(" When the user taught it, these actions did it: {}.", actions.join("; "))
    };
    format!(
        "[Running Routine]\nThe instruction is step {step} of {steps} of the routine \"{routine}\". Do only this step.{how} The \
         screen may differ from then, so check first that this step fits what you see now, and find everything on the current \
         screen. If the wrong window or page is in front, or something the step needs is missing, do not guess: return actions: \
         [], done: false, needsVerification: false, and say briefly in spokenReply what is different. This step is \
         the whole request that done is about: the next one begins as soon as it is done, and rests on it."
    )
}

fn new_task(instruction: &str) -> TaskRecord {
    let title = instruction.chars().take(64).collect();
    TaskRecord { id: 0, title, state: TaskState::Active, summary: String::new(), updated_at: unix_seconds() }
}
