//! What was cut off: a sentence that broke off in the middle, and a turn that ended before its instruction
//! was carried out. Neither is lost.

use super::hearing::{Heard, Speech};
use super::{Actor, Instruction, Microphone, OFFER, Signal, spoken};
use crate::desktop_request::is_unfinished;
use crate::engine::{Ahead, CONTINUE};
use crate::voice_sleep::should_stop_voice;
use std::time::Duration;
use tokio::time::Instant;

/// How long a sentence that broke off waits for its end. Then it is carried out as it is, because the last
/// word can mislead: "choose option A" is whole.
const REST: Duration = Duration::from_secs(3);

/// The beginning of a sentence, such as "write an email to".
pub(super) struct Beginning {
    pub(super) text: String,
    /// When the user stopped speaking.
    pub(super) end_ms: f64,
    /// `None` while the user is speaking or pressing the talk key, which decides what becomes of it.
    pub(super) until: Option<Instant>,
}

impl Beginning {
    /// `None` if `text` is a whole sentence.
    fn new(text: &str, end_ms: f64) -> Option<Self> {
        // What the speech recognition puts after it would end up in the middle of the whole.
        let open = text.trim_end().trim_end_matches(['.', '…', '-']).trim_end();
        is_unfinished(text).then(|| Self { text: open.to_owned(), end_ms, until: None })
    }

    /// The whole sentence.
    pub(super) fn with(&self, rest: &str) -> String {
        format!("{} {}", self.text, rest.trim())
    }
}

impl Actor {
    /// Keeps a sentence that broke off until the user goes on with it. Gives back what began with one that can
    /// be carried out.
    pub(super) fn keep_beginning(&mut self, text: &str, end_ms: f64, ahead: Option<Ahead>) -> Result<(), Option<Ahead>> {
        // What the user says while something waits for them or runs replaces that at once.
        let is_free = self.turn.is_none() && self.request.is_none() && self.view.confirmation.is_none();
        // Without the microphone nothing more can come.
        let can_wait = is_free && self.view.microphone == Microphone::On;
        let Some(beginning) = Beginning::new(text, end_ms).filter(|_| can_wait) else { return Err(ahead) };
        self.hearing.ahead = ahead;
        self.hearing.beginning = Some(beginning);
        self.wait_for_rest();
        Ok(())
    }

    /// Listens for the rest of a sentence that broke off, from now on.
    pub(super) fn wait_for_rest(&mut self) {
        if let Some(beginning) = &mut self.hearing.beginning {
            beginning.until = Some(Instant::now() + REST);
        }
        self.rest();
        self.show_words("");
    }

    /// Whether the user has said more of a sentence that broke off, and its text is still being made.
    pub(super) fn hears_the_rest(&self) -> bool {
        self.hearing.beginning.is_some() && self.hearing.speech.as_ref().is_some_and(Speech::is_over)
    }

    /// Adds what was said before the talk key went down, whose release decides what becomes of all of it. False
    /// if there is nothing to add it to, no text, or a command, which is not a part of the sentence.
    pub(super) fn add_to_beginning(&mut self, heard: &Heard) -> bool {
        let (Some(beginning), Ok(text)) = (&mut self.hearing.beginning, &heard.text) else { return false };
        if should_stop_voice(text) || spoken::command(text).is_some() {
            return false;
        }
        if text.contains(char::is_alphanumeric) {
            beginning.text = beginning.with(text);
            beginning.end_ms = heard.end_ms;
        }
        true
    }

    /// Carries out the beginning of a sentence as it is. False if there is none.
    pub(super) fn send_beginning(&mut self) -> bool {
        let Some(Beginning { text, end_ms, .. }) = self.hearing.beginning.take() else { return false };
        let ahead = self.hearing.ahead.take();
        self.instruct_begun(Instruction { text, spoken_ms: Some(end_ms) }, ahead);
        true
    }

    /// Puts what the user was saying into the text field, where they can finish it.
    pub(super) fn write_down(&self, words: String) {
        if !words.is_empty() {
            self.signal(Signal::Draft(words));
        }
    }

    /// Looks up what was cut off last. While a turn runs there is nothing to offer.
    pub(super) fn look_for_unfinished(&mut self) {
        self.view.unfinished = if self.turn.is_none() { self.engine.unfinished() } else { None };
    }

    /// Goes on with it.
    pub(super) fn go_on(&mut self) {
        self.instruct(Instruction { text: CONTINUE.into(), spoken_ms: None });
    }

    /// Offers with the notice to go on. It stays for longer, because the user has to decide.
    pub(super) fn offer_to_continue(&mut self) {
        self.view.offers_to_continue = true;
        self.expiry = Some(Instant::now() + OFFER);
    }
}

#[test]
fn a_sentence_is_joined_without_what_marks_its_end() {
    let whole = |text, rest| Beginning::new(text, 0.0).map(|beginning| beginning.with(rest));
    assert_eq!(whole("Write an email to...", " Sam").as_deref(), Some("Write an email to Sam"));
    assert_eq!(whole("Write an email to.", "Sam").as_deref(), Some("Write an email to Sam"));
    assert_eq!(whole("Buy milk,", "eggs and bread").as_deref(), Some("Buy milk, eggs and bread"));
    assert_eq!(whole("Open the draft.", "Sam"), None);
}
