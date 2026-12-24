//! What was said with pauses in between. The texts of the parts can come in any order.

use super::hearing::{Heard, Speech};
use super::spoken;
use crate::voice_sleep::should_stop_voice;

#[derive(Default)]
pub(super) struct Parts(Vec<Part>);

/// What was said up to a pause.
pub(super) struct Part {
    pub(super) speech: Speech,
    pub(super) heard: Option<Heard>,
}

impl Part {
    fn text(&self) -> Option<&str> {
        self.heard.as_ref()?.text.as_deref().ok()
    }
}

impl Parts {
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn add(&mut self, part: Part) {
        self.0.push(part);
    }

    pub(super) fn into_last(self) -> Option<Part> {
        self.0.into_iter().last()
    }

    /// Takes the text of one of the parts. Gives it back if it belongs to something else.
    pub(super) fn hear(&mut self, id: u64, heard: Heard) -> Result<(), Heard> {
        match self.0.iter_mut().find(|part| part.speech.id() == id) {
            Some(part) => {
                part.heard = Some(heard);
                Ok(())
            }
            None => Err(heard),
        }
    }

    /// The words of all parts. `None` if a part of them is not known, without which the rest could mean
    /// something else.
    pub(super) fn known(&self) -> Option<String> {
        self.0.iter().all(|part| part.text().is_some()).then(|| self.words())
    }

    /// The words that are known so far.
    pub(super) fn words(&self) -> String {
        let texts = self.0.iter().filter_map(Part::text);
        texts.map(str::trim).filter(|text| text.contains(char::is_alphanumeric)).collect::<Vec<_>>().join(" ")
    }

    /// Leaves out what came before the last command, such as "cancel". Tells whether there was one.
    pub(super) fn begin_at_command(&mut self) -> bool {
        let is_command = |text| should_stop_voice(text) || spoken::command(text).is_some();
        let Some(at) = self.0.iter().rposition(|part| part.text().is_some_and(is_command)) else { return false };
        // What came after it is an instruction of its own.
        let is_last = at + 1 == self.0.len();
        self.0.drain(..if is_last { at } else { at + 1 });
        true
    }

    /// Whether no text is missing. One that could not be made is not missing.
    pub(super) fn all_heard(&self) -> bool {
        self.0.iter().all(|part| part.heard.is_some())
    }

    /// Everything that was said, as if there had been no pauses. `None` while a text is missing.
    pub(super) fn whole(&mut self) -> Option<Heard> {
        if !self.all_heard() {
            return None;
        }
        let words = self.words();
        let heard = self.0.drain(..).filter_map(|part| part.heard);
        heard
            .reduce(|first, next| Heard {
                // Half an instruction can mean something else.
                text: first.text.and(next.text),
                end_ms: next.end_ms,
                // An answer counts for what was asked when it began.
                question: first.question,
            })
            .map(|heard| Heard { text: heard.text.map(|_| words), ..heard })
    }
}
