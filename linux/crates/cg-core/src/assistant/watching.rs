//! What the engine watches for in the background, and how the user hears about it or ends it.
//!
//! Watching needs the shared screen. So the screen stays shared when only the microphone is turned off, and until
//! the last watch is over.

use super::{ActivityKind, Actor, Cue, Microphone, OFFER, Signal};
use crate::engine::WatchEvent;
use crate::phrases::ending;

const NOTHING_WATCHED: &str = "Nothing is watched any more.";

impl Actor {
    /// Ends the watches that `text` asks to end. False if it is something else, such as a video to stop.
    pub(super) fn is_about_watching(&mut self, text: &str) -> bool {
        let Some(ending) = ending(text) else { return false };
        let stopped = self.engine.stop_watching(|watch| ending.is_about(&format!("{} {}", watch.goal, watch.instruction)));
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
                self.notify_for(OFFER, &message);
                self.signal(Signal::Cue(Cue::Done));
            }
        }
    }
}
