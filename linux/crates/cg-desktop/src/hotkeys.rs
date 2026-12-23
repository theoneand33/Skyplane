//! Global shortcuts. On Linux they come through [`Hotkeys`] or [`receive`]; on macOS and
//! Windows the program's window asks for them.

mod keys;
#[cfg(target_os = "linux")]
mod portal;
#[cfg(target_os = "linux")]
mod presses;

pub use keys::{Edge, Keys};
#[cfg(target_os = "linux")]
pub use portal::Hotkeys;
#[cfg(target_os = "linux")]
pub use presses::{press, receive, release};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Hotkey {
    /// Starts and stops listening, or listens while it is held.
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
