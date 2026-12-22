//! Global shortcuts. On Linux they come through [`Hotkeys`] or [`receive`]; on macOS the program's window
//! asks for them.

#[cfg(target_os = "linux")]
mod portal;
#[cfg(target_os = "linux")]
mod presses;

#[cfg(target_os = "linux")]
pub use portal::Hotkeys;
#[cfg(target_os = "linux")]
pub use presses::{press, receive};

use std::time::Duration;

/// A second press of the same shortcut within this time is a bounce.
const DEBOUNCE: Duration = Duration::from_millis(180);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Hotkey {
    /// Starts and stops listening.
    Voice,
    /// Opens and closes the text field.
    Composer,
    /// Stops everything at once.
    Stop,
}

impl Hotkey {
    pub const ALL: [Self; 3] = [Self::Voice, Self::Composer, Self::Stop];

    pub fn id(self) -> &'static str {
        match self {
            Self::Voice => "voice",
            Self::Composer => "composer",
            Self::Stop => "stop",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|key| key.id() == id)
    }
}

/// Drops presses that follow another of the same shortcut too closely.
#[derive(Debug, Default)]
pub struct Debounce(Vec<(Hotkey, Duration)>);

impl Debounce {
    /// `at` is on any clock that only moves forward.
    pub fn accepts(&mut self, key: Hotkey, at: Duration) -> bool {
        let last = self.0.iter().find(|(pressed, _)| *pressed == key).map(|(_, at)| *at);
        if last.is_some_and(|last| at.saturating_sub(last) < DEBOUNCE) {
            return false;
        }
        self.0.retain(|(pressed, _)| *pressed != key);
        self.0.push((key, at));
        true
    }
}
