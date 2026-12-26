//! What the user can say that means something to Skyplane itself, without the model. Each kind of phrase has a module.
//!
//! This knows only words: neither what is going on nor what is done about it.

mod commands;
pub(crate) mod courtesy;
mod going_on;
/// Open to `speech_cleanup`, which `desktop_request` needs, and so this module too.
pub(crate) mod teaching;
mod watching;

pub(crate) use commands::{Command, command};
pub(crate) use going_on::{adds_nothing, goes_on};
pub use teaching::{Request, about_routine};
pub(crate) use teaching::{as_word, taught_word};
pub(crate) use watching::ending;

use crate::confirmation::{ConfirmationReply, classify};
use crate::desktop_request;

/// Whether `text` already means something, so that it cannot be the name of a routine or stand for a word.
pub(crate) fn means_something(text: &str) -> bool {
    command(text).is_some()
        || classify(text, None) != ConfirmationReply::NewInstruction
        || goes_on(text)
        || ending(text).is_some()
        || about_routine(text).is_some()
        || taught_word(text).is_some()
        || desktop_request::parse(text).is_some()
}

#[test]
fn every_kind_of_phrase_is_taken() {
    for text in [
        "stop listening",
        "share my screen",
        "yes",
        "continue",
        "stop watching",
        "deja de vigilar la descarga",
        "teach a routine",
        "learn the word Siobhan",
        "scroll down",
    ] {
        assert!(means_something(text), "{text}");
    }
    for text in ["my morning", "shove on", "informe diario"] {
        assert!(!means_something(text), "{text}");
    }
}
