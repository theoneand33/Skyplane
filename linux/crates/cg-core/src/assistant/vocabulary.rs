//! Learning the user's own words, from what they teach and what they type.

use super::Actor;
use crate::desktop_request::addresses;
use crate::vocabulary::{self, Word};

impl Actor {
    /// Learns the word that `text` teaches. False if it is something else.
    pub(super) fn is_about_words(&mut self, text: &str) -> bool {
        let Some(word) = vocabulary::parse(text) else { return false };
        let answer = match vocabulary::teach(&self.memory, word) {
            Ok(Word { text, heard }) if heard.is_empty() => format!("Learned “{text}”. If the spelling is wrong, type it."),
            Ok(Word { text, heard }) => format!("Learned “{text}”, also when it sounds like “{}”.", heard.join("”, “")),
            Err(error) => error.to_string(),
        };
        self.rest();
        self.notify(&answer);
        true
    }

    /// Learns the addresses in an instruction that the user typed, so that they can say them later. What was only
    /// heard may be wrong itself.
    pub(super) fn pick_up_addresses(&self, typed: &str) {
        for address in addresses(typed) {
            // Without its memory Skyplane still works.
            let _ = vocabulary::pick_up(&self.memory, &address);
        }
    }
}
