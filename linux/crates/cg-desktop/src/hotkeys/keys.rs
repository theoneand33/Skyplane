//! Makes clean presses and releases of what a desktop reports.

use super::Hotkey;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;
use tokio::time::Instant;

/// A second press of the same shortcut within this time is a bounce.
const DEBOUNCE: Duration = Duration::from_millis(180);
/// A key that is held repeats at least this often. The first repeat takes longest.
const REPEAT: Duration = Duration::from_millis(700);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Pressed {
        /// Whether `Released` will come when the key goes up, as far as one can know.
        release_follows: bool,
    },
    Released {
        held: Duration,
    },
}

/// The shortcuts as one source reports them. What counts goes to the channel.
#[derive(Debug)]
pub struct Keys {
    edges: UnboundedSender<(Hotkey, Edge)>,
    states: [State; Hotkey::ALL.len()],
}

#[derive(Debug, Default, Clone, Copy)]
struct State {
    position: Position,
    /// The last press that counted.
    pressed: Option<Instant>,
    /// The last report of a press.
    reported: Option<Instant>,
    /// A release whose press has not arrived.
    early_release: Option<Instant>,
    /// Whether the last hold ended with a release. `None` before the first.
    releases: Option<bool>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Position {
    #[default]
    Up,
    Down,
    /// Down, but the press did not count.
    Bounced,
}

impl Keys {
    pub fn new(edges: UnboundedSender<(Hotkey, Edge)>) -> Self {
        Self { edges, states: Default::default() }
    }

    /// The key went down `at` this time. `release_follows` is what the source says about itself; what its
    /// keys do counts for more.
    pub fn press(&mut self, key: Hotkey, release_follows: bool, at: Instant) {
        let state = &mut self.states[key as usize];
        let within = |time: Option<Instant>, limit| time.is_some_and(|time| at.saturating_duration_since(time) < limit);
        let release_follows = state.releases.unwrap_or(release_follows);
        let repeats = state.position == Position::Down && release_follows && within(state.reported, REPEAT);
        state.reported = Some(at);
        if repeats {
            return;
        }
        if within(state.pressed, DEBOUNCE) {
            if state.position == Position::Up {
                state.position = Position::Bounced;
            }
            return;
        }
        state.pressed = Some(at);
        if let Some(released) = state.early_release.take().filter(|released| *released >= at) {
            self.send(key, Edge::Pressed { release_follows: true });
            return self.send(key, Edge::Released { held: released - at });
        }
        if state.position == Position::Down {
            // The release was lost, or there never is one.
            state.releases = Some(false);
        }
        state.position = Position::Down;
        let release_follows = state.releases.unwrap_or(release_follows);
        self.send(key, Edge::Pressed { release_follows });
    }

    pub fn release(&mut self, key: Hotkey, at: Instant) {
        let state = &mut self.states[key as usize];
        state.releases = Some(true);
        match (std::mem::take(&mut state.position), state.pressed) {
            (Position::Down, Some(pressed)) => {
                self.send(key, Edge::Released { held: at.saturating_duration_since(pressed) });
            }
            (Position::Bounced, _) => {}
            _ => state.early_release = Some(at),
        }
    }

    fn send(&self, key: Hotkey, edge: Edge) {
        // The receiver is gone only while the program ends.
        let _ = self.edges.send((key, edge));
    }
}
