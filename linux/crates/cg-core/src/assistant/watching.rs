//! What the engine watches for in the background, and how the user hears about it or ends it.
//!
//! Watching needs the shared screen. So the screen stays shared when only the microphone is turned off, and until
//! the last watch is over.

use super::{ActivityKind, Actor, Cue, Microphone, OFFER, Signal};
use crate::desktop_request::without_politeness;
use crate::engine::{Watch, WatchEvent};
use crate::text::{fold_words, patterns};
use tokio::time::Instant;

const NOTHING_WATCHED: &str = "Nothing is watched any more.";

/// What the user can say to end it, in English and Spanish.
#[derive(Debug, Clone, PartialEq)]
enum Ending {
    All,
    /// The words that name one of them, folded.
    About(String),
}

fn parse(text: &str) -> Option<Ending> {
    let forms = patterns![
        r"(?i)^(?:stop|quit|cancel)\s+(?:watching|monitoring)(?:\s+(.+))?$",
        r"(?i)^(?:deja|para|dejar|parar)\s+de\s+(?:vigilar|monitorizar|monitorear)(?:\s+(.+))?$"
    ];
    let text = without_politeness(text);
    let form = forms.iter().find(|form| form.find(&text).is_some())?;
    const EVERYTHING: &[&str] =
        &["it", "that", "this", "for it", "for that", "for this", "everything", "all", "all of it", "now", "eso", "esto", "todo"];
    let named = form.capture(&text).map(fold_words).filter(|named| !EVERYTHING.contains(&named.as_str()));
    Some(named.map_or(Ending::All, Ending::About))
}

/// Whether `text` ends a watch, so that it cannot be the name of something else.
pub(super) fn is_ending(text: &str) -> bool {
    parse(text).is_some()
}

impl Ending {
    fn is_about(&self, watch: &Watch) -> bool {
        const FILLERS: &[&str] =
            &["for", "the", "my", "this", "that", "to", "of", "a", "an", "el", "la", "los", "las", "mi", "de"];
        let Self::About(named) = self else { return true };
        let known = fold_words(&format!("{} {}", watch.goal, watch.instruction));
        let mut words = named.split(' ').filter(|word| !FILLERS.contains(word)).peekable();
        words.peek().is_some() && words.all(|word| known.split(' ').any(|known| known == word))
    }
}

impl Actor {
    /// Ends the watches that `text` asks to end. False if it is something else, such as a video to stop.
    pub(super) fn is_about_watching(&mut self, text: &str) -> bool {
        let Some(ending) = parse(text) else { return false };
        let stopped = self.engine.stop_watching(|watch| ending.is_about(watch));
        if stopped > 0 {
            self.end_unused_sharing();
            if self.view.confirmation.is_none() {
                self.view.page = None;
            }
            if self.turn.is_none() {
                self.rest();
            }
            self.notify("Stopped watching.");
        }
        stopped > 0
    }

    pub(super) fn is_watching(&self) -> bool {
        !self.engine.watches().is_empty()
    }

    /// The user is done with talking. What they want to be told about goes on.
    pub(super) fn stop_talking(&mut self) {
        self.shares_to_watch = self.is_watching();
        self.end(self.shares_to_watch);
    }

    /// Ends sharing that went on only for the watches, once there are none.
    pub(super) fn end_unused_sharing(&mut self) {
        let is_unused = self.turn.is_none() && self.view.microphone == Microphone::Off;
        if self.shares_to_watch && is_unused && !self.is_watching() {
            self.unshare("Stopped");
        }
    }

    /// Ends sharing for a reason that the user may not connect with the watches.
    pub(super) fn unshare_and_tell(&mut self, reason: &'static str) {
        let was_watching = self.is_watching();
        self.unshare(reason);
        if was_watching {
            self.notify(NOTHING_WATCHED);
        }
    }

    /// Nobody is left to ask about what is watched.
    pub(super) fn lose_watcher(&mut self) {
        if self.engine.stop_watching(|_| true) > 0 {
            self.notify(NOTHING_WATCHED);
        }
    }

    pub(super) fn watch_event(&mut self, event: WatchEvent) {
        self.view.watches = self.engine.watches().into_iter().map(|watch| watch.goal).collect();
        match event {
            // The answer came while sharing was being stopped.
            WatchEvent::Started(_) if !self.is_sharing() => {
                self.engine.stop_watching(|_| true);
            }
            WatchEvent::Started(watch) => self.notify(&format!("Watching. You will be told when {}.", watch.goal)),
            WatchEvent::Stopped => {}
            WatchEvent::Over(message) => {
                self.end_unused_sharing();
                self.log(ActivityKind::Reply, &message);
                self.notify(&message);
                self.expiry = Some(Instant::now() + OFFER);
                self.signal(Signal::Cue(Cue::Done));
            }
        }
    }
}

#[test]
fn only_words_that_end_a_watch_are_taken_for_that() {
    let about = |words: &str| Some(Ending::About(words.into()));
    for (text, ending) in [
        ("Hey Skyplane, stop watching", Some(Ending::All)),
        ("stop watching that, please", Some(Ending::All)),
        ("Deja de vigilar", Some(Ending::All)),
        ("stop watching the download", about("the download")),
        ("para de vigilar la descarga", about("la descarga")),
        ("watch this video", None),
        ("stop", None),
    ] {
        assert_eq!(parse(text), ending, "{text}");
    }
    let watch = Watch {
        goal: "the download of ubuntu.iso in Firefox has finished".into(),
        instruction: "Avísame cuando termine la descarga".into(),
    };
    for (words, is_about) in
        [("the download", true), ("la descarga", true), ("ubuntu iso", true), ("netflix", false), ("the", false)]
    {
        assert_eq!(Ending::About(words.into()).is_about(&watch), is_about, "{words}");
    }
}
