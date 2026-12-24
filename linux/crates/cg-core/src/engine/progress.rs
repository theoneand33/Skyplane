//! How far an instruction has got, so that "continue" can go on after it was cut off instead of doing it all
//! again.

use super::Shared;
use super::early::TYPE_ON;
use crate::memory::{TaskRecord, Unfinished, likely_secret};
use crate::models::{ActionOutcome, DesktopAction, DesktopActionKind as Kind};
use crate::text::{fold_reply, pattern};
use std::fmt::Write;

/// Older steps are only counted.
const MAX_STEPS: usize = 20;
/// Of what a step was for, of what came of it, and of why the work ended.
const MAX_PART_CHARS: usize = 120;
const UNCERTAIN: &str = "was cut off, so it may or may not have happened";

/// The words that ask to go on, for the beginning of a pattern.
macro_rules! go_on {
    () => {
        r"^(?:(?:hey|ey|oye|sky ?plane|please|por favor|porfa|ok|okay|yes|si|now|ahora|can you|could you|puedes|podrias)[,\s]+)*(?:continue|continua|continuar|go on|keep going|carry on|resume|proceed|pick up where|sigue|seguir|retoma|retomar|retomalo)"
    };
}

/// Whether the user asks to go on with what was cut off, and names nothing else. "Continue with the second
/// one" does, "continue with Google" and "resume the video" do not.
pub(crate) fn goes_on(instruction: &str) -> bool {
    pattern!(
        concat!(go_on!(), r"(?:$|[,.\s]+(?:please|por favor|porfa|now|ahora|(?:with|con) (?:the (?:task|rest|first|second|third|next|last|other)|it|that|this|what|eso|esto|la tarea|lo|el resto)|where|donde|from where|desde donde|what|lo que|but|pero|it|that|this|eso|esto|the task|la tarea|working|trabajando|you left off)\b)")
    )
    .find(&fold_reply(instruction))
    .is_some()
}

/// Whether a request to go on says nothing about what to do, unlike "go on, but use blue".
pub(crate) fn adds_nothing(request: &str) -> bool {
    pattern!(concat!(
        go_on!(),
        r"(?:[,.\s]+(?:please|por favor|porfa|now|ahora|it|that|this|with it|with that|with this|eso|esto|con eso|con esto|the task|la tarea|working|trabajando|(?:from )?where (?:you|we|i) (?:left|stopped)(?: off)?|donde lo dejaste|you left off))*$"
    ))
    .find(&fold_reply(request))
    .is_some()
}

/// The instruction together with what the user has changed about it.
fn amended(instruction: &str, request: &str) -> String {
    if adds_nothing(request) || likely_secret(request).is_some() {
        instruction.into()
    } else {
        format!("{instruction}. Later: {request}")
    }
}

/// What is written down about the instruction that is being carried out.
pub(super) struct Progress {
    work: Unfinished,
    /// Actions that began and whose end is not known yet, by their ids.
    begun: Vec<(String, String)>,
}

impl Progress {
    fn begin(&mut self, action: &DesktopAction) {
        if action.kind != Kind::Wait {
            self.begun.push((action.id.clone(), describe(action.kind, &action.reason)));
        }
    }

    fn end(&mut self, outcome: &ActionOutcome) {
        let Some(at) = self.begun.iter().position(|(id, _)| *id == outcome.action_id) else { return };
        let (_, what) = self.begun.remove(at);
        // How to go on with a text holds only for the turn that typed its beginning.
        let detail = shorten(outcome.detail.split(TYPE_ON).next().unwrap_or_default());
        self.work.steps.push(if outcome.succeeded {
            format!("{what}: {detail}")
        } else if outcome.cancelled {
            format!("{what}: {UNCERTAIN}")
        } else if outcome.skipped_due_to_stale_frame || outcome.safe_to_replan {
            format!("{what}: not finished. {detail}")
        } else {
            // After a failed click nobody knows whether it arrived.
            format!("{what}: failed, but it may have happened. {detail}")
        });
        let surplus = self.work.steps.len().saturating_sub(MAX_STEPS);
        self.work.steps.drain(..surplus);
        self.work.forgotten += surplus;
    }

    /// As it has to be read if nothing more is heard of it.
    fn as_of_now(&self) -> Unfinished {
        let mut work = self.work.clone();
        work.steps.extend(self.begun.iter().map(|(_, what)| format!("{what}: {UNCERTAIN}")));
        work
    }
}

fn describe(kind: Kind, reason: &str) -> String {
    if reason.is_empty() { kind.as_str().to_owned() } else { format!("{} ({})", kind.as_str(), shorten(reason)) }
}

/// A secret is left out, but not what it belongs to: that a step was done has to be known.
pub(crate) fn shorten(text: &str) -> String {
    if likely_secret(text).is_some() {
        return "not shown".into();
    }
    text.trim_end().chars().take(MAX_PART_CHARS).collect()
}

impl Shared {
    /// What the user asks to go on with, if they do and there is something.
    pub(super) fn to_go_on_with(&self, task: &TaskRecord, instruction: &str) -> Option<Unfinished> {
        goes_on(instruction).then(|| self.remember(self.memory.unfinished(task.id)).flatten()).flatten()
    }

    /// Begins to write down how far `instruction` gets, or goes on with `left`. `None` if there is nothing to
    /// come back to.
    pub(super) fn progress(&self, task: &TaskRecord, instruction: &str, left: Option<&Unfinished>) -> Option<Progress> {
        let work = match left {
            Some(left) => {
                let work = Unfinished { reason: None, instruction: amended(&left.instruction, instruction), ..left.clone() };
                self.remember(self.memory.save_work(&work));
                work
            }
            None if adds_nothing(instruction) => return None,
            None => self.remember(self.memory.begin_work(task.id, instruction))?,
        };
        Some(Progress { work, begun: Vec::new() })
    }

    pub(super) fn step_begins(&self, progress: &mut Option<Progress>, action: &DesktopAction) {
        self.record(progress, |progress| progress.begin(action));
    }

    pub(super) fn step_ends(&self, progress: &mut Option<Progress>, outcome: &ActionOutcome) {
        self.record(progress, |progress| progress.end(outcome));
    }

    fn record(&self, progress: &mut Option<Progress>, change: impl FnOnce(&mut Progress)) {
        if let Some(progress) = progress {
            change(progress);
            self.remember(self.memory.save_work(&progress.as_of_now()));
        }
    }

    /// It was cut off, and the user may want to go on with it. Tells whether they can.
    pub(super) fn cut_off(&self, progress: Option<Progress>, reason: &str) -> bool {
        let work = progress.map(|progress| Unfinished { reason: Some(shorten(reason)), ..progress.as_of_now() });
        work.and_then(|work| self.remember(self.memory.save_work(&work))).is_some()
    }

    /// The instruction turned out to be nothing that one goes on with later. What it would have gone on with stays as
    /// it was `left`.
    pub(super) fn forget(&self, progress: Option<Progress>, left: Option<&Unfinished>) {
        match left {
            Some(left) => {
                self.remember(self.memory.save_work(left));
            }
            None => self.settle(progress),
        }
    }

    /// There is nothing left of it to go on with.
    pub(super) fn settle(&self, progress: Option<Progress>) {
        if let Some(progress) = progress {
            self.remember(self.memory.end_work(&progress.work));
        }
    }
}

/// What the model is told when the user asks to go on.
pub(super) fn render(left: &Unfinished) -> String {
    let reason = left.reason.as_deref().unwrap_or("Skyplane was closed");
    let mut text = format!(
        "[Unfinished Work]\nThe user wants you to go on with an instruction that was cut off ({reason}). It was: {}\n",
        left.instruction
    );
    if left.steps.is_empty() {
        text.push_str("Nothing of it was done yet.\n");
    } else {
        text.push_str("What was done, in order:\n");
        // Writing to a string cannot fail.
        if left.forgotten > 0 {
            let _ =
                writeln!(text, "- {} earlier steps that are not listed here, so do not take them as not done", left.forgotten);
        }
        for step in &left.steps {
            let _ = writeln!(text, "- {step}");
        }
    }
    text.push_str(
        "Look at the screen for how far it really got, because the user may have changed things since. Do only what is \
         left, and nothing twice. If the conversation shows that it was finished or replaced since, say so instead. If you cannot tell whether something was sent, submitted, bought or deleted, do not do \
         it again, and ask the user in spokenReply, with no actions and done: false, because it is not finished until \
         they have answered.",
    );
    text
}

#[cfg(test)]
mod tests {
    use super::goes_on;

    #[test]
    fn only_a_request_to_go_on_means_the_work_from_before() {
        for text in [
            "Continue",
            "continue.",
            "Continúa, please continue",
            "Please keep going!",
            "Continue where you left off",
            "OK, carry on with the second one",
            "Continue with the rest",
            "Could you resume",
            "Skyplane, go on, but use blue",
            "Sigue con eso",
            "Retómalo",
        ] {
            assert!(goes_on(text), "{text}");
        }
        for text in [
            "Resume the video",
            "Open my resume",
            "Continue watching the film",
            "Continue with Google",
            "Go on and open Firefox",
            "Go on Reddit",
            "Don't continue",
            "",
        ] {
            assert!(!goes_on(text), "{text}");
        }
    }
}
