//! Tells the engine what the user is saying before they have finished, so that it can begin.

use super::{Actor, spoken};
use crate::desktop_request::is_whole;
use crate::speech_cleanup::clean;
use crate::voice_sleep::should_stop_voice;

impl Actor {
    /// The user has said `latest` since the last pause, and may be in the middle of a word.
    pub(super) fn hear_ahead(&mut self, latest: &str) {
        if let Some(words) = self.words_so_far(latest) {
            self.listen_ahead();
            if let Some(ahead) = &self.hearing.ahead {
                ahead.hear(&words);
            }
        }
    }

    /// The user has said `latest` since the last pause, and is silent.
    pub(super) fn pause_ahead(&mut self, latest: &str) {
        let Some(words) = self.words_so_far(latest) else { return };
        if !self.hearing.is_held() && is_whole(&words) {
            self.voice.expect_end();
        }
        if should_stop_voice(&words) || spoken::command(&words).is_some() {
            return;
        }
        self.listen_ahead();
        if let Some(ahead) = &self.hearing.ahead {
            ahead.pause(&words);
        }
    }

    /// The user begins to speak, which is a new instruction unless the talk key is held or they go on with a
    /// sentence that broke off.
    pub(super) fn speak_ahead(&mut self) {
        if !self.hearing.is_held() && self.hearing.beginning.is_none() {
            self.hearing.ahead = None;
        } else if let Some(ahead) = &self.hearing.ahead {
            ahead.go_on();
        }
    }

    /// The instruction up to now, as its final text would have it. `None` while a part of it is missing.
    fn words_so_far(&self, latest: &str) -> Option<String> {
        let before = match &self.hearing.hold {
            Some(hold) if hold.waits() => hold.parts.known().filter(|_| !hold.is_released())?,
            _ => match &self.hearing.beginning {
                Some(beginning) => beginning.with(&beginning.rest.known()?),
                None => String::new(),
            },
        };
        let words = clean([before.as_str(), latest.trim()].join(" ").trim());
        words.contains(char::is_alphanumeric).then_some(words)
    }

    /// Only for an instruction that could be carried out at once, and not for an answer to a question or for what
    /// the user looks over first.
    fn listen_ahead(&mut self) {
        let is_free = self.turn.is_none() && self.request.is_none() && self.view.confirmation.is_none();
        let is_free = is_free && !self.view.reviews_speech;
        if self.hearing.ahead.is_none() && is_free && self.has_provider && self.is_sharing() {
            let (settled, done) = self.take_turns();
            self.hearing.ahead = Some(self.engine.listen_ahead(settled, done));
        }
    }
}
