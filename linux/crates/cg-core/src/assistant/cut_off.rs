//! What was cut off: a sentence that broke off in the middle, and a turn that ended before its instruction
//! was carried out. Neither is lost.

use super::hearing::Speech;
use super::parts::Parts;
use super::{Actor, Instruction, Microphone, OFFER, Origin, Signal};
use crate::desktop_request::is_unfinished;
use crate::engine::{Ahead, CONTINUE};
use crate::memory::LogKind;
use crate::speech_cleanup::awaits_correction;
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
    /// What was said after it, until all of that is known.
    pub(super) rest: Parts,
}

impl Beginning {
    /// `None` if `text` is a whole sentence.
    fn new(text: &str, end_ms: f64) -> Option<Self> {
        // What the speech recognition puts after it would end up in the middle of the whole.
        let open = text.trim_end().trim_end_matches(['.', '…', '-']).trim_end();
        is_unfinished(text).then(|| Self { text: open.to_owned(), end_ms, until: None, rest: Parts::default() })
    }

    /// The whole sentence.
    pub(super) fn with(&self, rest: &str) -> String {
        let rest = rest.trim();
        // What comes after a "no wait" can be a new sentence, whose capital makes it no name.
        let pause = if !rest.is_empty() && awaits_correction(&self.text) { "…" } else { "" };
        format!("{}{pause} {rest}", self.text).trim_end().to_owned()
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

    /// Whether the user has said more of a sentence that broke off, and it is not known yet what.
    pub(super) fn hears_the_rest(&self) -> bool {
        let is_over = self.hearing.speech.as_ref().is_some_and(Speech::is_over);
        self.hearing.beginning.as_ref().is_some_and(|beginning| is_over || !beginning.rest.is_empty())
    }

    /// Goes on with a sentence that broke off once all that was said after it is known. While the talk key is
    /// down, its release decides what becomes of it.
    pub(super) fn take_rest(&mut self) {
        if self.hearing.speech.is_some() || self.hearing.is_held() {
            return;
        }
        let Some(beginning) = &mut self.hearing.beginning else { return };
        if !beginning.rest.all_heard() {
            return self.transcribing();
        }
        let is_replaced = beginning.rest.begin_at_command();
        let Some(rest) = beginning.rest.whole() else { return };
        if is_replaced {
            self.hearing.beginning = None;
        }
        self.understand(rest);
    }

    /// Carries out the beginning of a sentence as it is. False if there is none.
    pub(super) fn send_beginning(&mut self) -> bool {
        let Some(Beginning { text, end_ms, .. }) = self.hearing.beginning.take() else { return false };
        let ahead = self.hearing.ahead.take();
        self.take_spoken(text, end_ms, ahead);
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

    pub(super) fn go_on(&mut self) {
        self.write_history(LogKind::Asked, CONTINUE);
        if let Some(text) = self.view.unfinished.clone() {
            self.signal(Signal::Sent(text));
        }
        self.instruct(Instruction { text: CONTINUE.into(), origin: Origin::Chosen });
    }

    /// Offers with the notice to go on. It stays for longer, because the user has to decide.
    pub(super) fn offer_to_continue(&mut self) {
        if let Some(notice) = &mut self.notice {
            (notice.offers_to_continue, notice.until) = (true, Some(Instant::now() + OFFER));
        }
    }

    /// The same for what failed. With `offers_to_continue` only what is left is tried again.
    pub(super) fn offer_to_retry(&mut self) {
        if let Some(notice) = &mut self.notice {
            (notice.offers_to_retry, notice.until) = (true, Some(Instant::now() + OFFER));
        }
    }
}

#[test]
fn a_sentence_is_joined_without_what_marks_its_end() {
    let whole = |text, rest| Beginning::new(text, 0.0).map(|beginning| beginning.with(rest));
    assert_eq!(whole("Write an email to...", " Sam").as_deref(), Some("Write an email to Sam"));
    assert_eq!(whole("Write an email to.", "Sam").as_deref(), Some("Write an email to Sam"));
    assert_eq!(whole("Buy milk,", "eggs and bread").as_deref(), Some("Buy milk, eggs and bread"));
    assert_eq!(whole("Call Sam, no wait.", "Nothing").as_deref(), Some("Call Sam, no wait… Nothing"));
    assert_eq!(whole("Open the draft.", "Sam"), None);
}
