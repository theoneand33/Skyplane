//! The talk key. A tap does what the microphone's button does; while the key is held, everything that is
//! said becomes one instruction, which the release sends off.
//!
//! The voice detector still ends an utterance at each pause. Their texts are kept here and joined, so a
//! hold can last longer than an utterance, and its text is nearly ready when the key goes up.

use super::hearing::Heard;
use super::parts::{Part, Parts};
use super::{Actor, AssistantState, Message, Microphone, SharingState};
use crate::speech_cleanup::clean;
use std::time::Duration;

/// A key that is up again before this was tapped.
const TAP: Duration = Duration::from_millis(400);

pub(super) struct Hold {
    /// Whether what is said waits for the release. Where a release may never come, each pause sends it
    /// off as without a key.
    waits: bool,
    /// Whether the microphone was on already. What a tap does then is decided by the release.
    was_on: bool,
    /// Whether a question was left open because the user may be about to answer it.
    spares_question: bool,
    phase: Phase,
    pub(super) parts: Parts,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Held,
    /// The key is up. What the microphone has heard by then is still coming in.
    Released,
    /// Only texts are missing.
    AllHeard,
}

impl Hold {
    pub(super) fn waits(&self) -> bool {
        self.waits
    }

    pub(super) fn is_released(&self) -> bool {
        self.phase != Phase::Held
    }

    /// Everything that was said, once no more can come.
    fn whole(&mut self) -> Option<Heard> {
        if self.phase == Phase::AllHeard { self.parts.whole() } else { None }
    }
}

impl Actor {
    /// The talk key went down. `release_follows` tells whether the desktop will report that it goes up.
    pub(super) fn press_talk(&mut self, release_follows: bool) {
        if self.ends_hold() {
            return;
        }
        let was_on = self.view.microphone == Microphone::On;
        let spares_question = release_follows && !was_on && (self.view.confirmation.is_some() || self.request.is_some());
        match self.view.microphone {
            Microphone::On if release_follows => self.pause_for_talk(),
            Microphone::Off => self.listen(spares_question),
            Microphone::On | Microphone::Starting => self.toggle_voice(),
        }
        if self.view.microphone != Microphone::Off {
            let (phase, parts) = (Phase::Held, Parts::default());
            self.hearing.hold = Some(Hold { waits: release_follows, was_on, spares_question, phase, parts });
        }
    }

    /// A tap and a hold both end what is going on. It cannot wait for the release: until then the user holds
    /// keys that would turn a click into something else.
    fn pause_for_talk(&mut self) {
        if self.view.confirmation.is_some() {
            return;
        }
        if !self.hears_the_rest() {
            self.hearing.forget_finished_speech();
        }
        if let Some(beginning) = &mut self.hearing.beginning {
            beginning.until = None;
        }
        self.stop_turn("New instruction");
        if self.request.is_none() && !matches!(self.view.state, AssistantState::Listening { .. }) {
            self.rest();
        }
    }

    pub(super) fn release_talk(&mut self, held: Duration) {
        let Some(hold) = self.hearing.hold.take_if(|hold| hold.phase == Phase::Held) else { return };
        if held >= TAP {
            return self.let_go(hold);
        }
        if hold.spares_question {
            self.drop_question();
        }
        match hold.parts.into_last() {
            // It ended just after the press, which would have sent it off.
            Some(part) => self.go_on_with(part),
            None if hold.was_on && hold.waits => self.toggle_voice(),
            None => {}
        }
    }

    /// Whether the user wanted to end a hold whose release never came. One that is being worked on makes
    /// way for what they want now.
    pub(super) fn ends_hold(&mut self) -> bool {
        let Some(hold) = self.hearing.hold.take() else { return false };
        if hold.is_released() {
            self.stop_listening();
            return false;
        }
        let waits = hold.waits;
        if waits {
            self.let_go(hold);
        }
        waits
    }

    fn let_go(&mut self, hold: Hold) {
        // A hold is an instruction of its own.
        if self.hearing.beginning.take().is_some() {
            self.hearing.forget_finished_speech();
        }
        if self.view.microphone == Microphone::On {
            self.hearing.hold = Some(Hold { phase: Phase::Released, ..hold });
            self.finish_utterance();
        } else {
            self.nothing_said();
        }
    }

    /// The microphone is closed, and everything it heard has arrived.
    pub(super) fn all_heard(&mut self) {
        self.hearing.events = None;
        let Some(hold) = &mut self.hearing.hold else { return };
        hold.phase = Phase::AllHeard;
        if !hold.parts.is_empty() {
            self.transcribing();
            return self.send_hold();
        }
        self.hearing.hold = None;
        // Otherwise it was sent off at a pause already. What has not ended by now never will.
        if self.hearing.speech.as_ref().is_none_or(|speech| !speech.is_over()) {
            self.nothing_said();
        }
    }

    /// Sends off what was said once all of it is known.
    pub(super) fn send_hold(&mut self) {
        let Some(whole) = self.hearing.hold.as_mut().and_then(Hold::whole) else { return };
        self.hearing.hold = None;
        if whole.text.as_ref().is_ok_and(String::is_empty) {
            self.nothing_said()
        } else {
            self.understand(whole)
        }
        // The key has closed its page, and this may not have answered it.
        self.open_question();
    }

    /// Closes the microphone and leaves alone what goes on without it.
    fn nothing_said(&mut self) {
        if self.turn.is_none() && self.request.is_none() {
            return self.stop_talking();
        }
        self.stop_listening();
        self.open_question();
        if self.turn.is_none() {
            self.rest();
            // It waited without a limit in the text field, which the key has closed.
            if self.request.is_some() && self.view.sharing == SharingState::Off {
                self.remind_of_request();
            }
        }
    }

    /// Treats what was said as if no key had been held.
    fn go_on_with(&mut self, part: Part) {
        if let Some(beginning) = &mut self.hearing.beginning {
            beginning.rest.add(part);
            return self.take_rest();
        }
        if self.hearing.speech.is_some() {
            // They are saying something else by now.
            return;
        }
        match part.heard {
            Some(heard) => self.understand(heard),
            None => {
                self.hearing.speech = Some(part.speech);
                self.transcribing();
            }
        }
    }

    /// A tap starts something new, whatever was asked before.
    fn drop_question(&mut self) {
        self.stop_turn("New instruction");
        self.dismiss_notice();
        if self.view.microphone == Microphone::Starting {
            self.starting_microphone();
        } else {
            self.rest();
        }
    }

    /// Asks the microphone for what is being said, without waiting for a pause.
    pub(super) fn finish_utterance(&mut self) {
        if let Some(beginning) = &mut self.hearing.beginning {
            // The answer decides what becomes of it.
            beginning.until = None;
        }
        let (attempt, voice, messages) = (self.hearing.attempt, self.voice.clone(), self.messages.clone());
        tokio::spawn(async move { messages.send(Message::Finished(attempt, voice.finish_utterance().await)) });
    }

    /// Shows what was said before the last pause, and after it.
    pub(super) fn show_words(&mut self, latest: &str) {
        let words = clean([self.words_before().as_str(), latest].join(" ").trim());
        self.hearing.words.clone_from(&words);
        // In any other state the whole of it is already being worked on.
        if let AssistantState::Listening { partial_transcript } = &mut self.view.state {
            *partial_transcript = words;
        }
    }

    /// The part of it that came before the last pause.
    fn words_before(&self) -> String {
        match (&self.hearing.hold, &self.hearing.beginning) {
            (Some(hold), _) if hold.waits() => hold.parts.words(),
            (_, Some(beginning)) => beginning.with(&beginning.rest.words()),
            _ => String::new(),
        }
    }
}
