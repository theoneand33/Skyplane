//! Pointer and keyboard events.

#[cfg(target_os = "macos")]
mod events;
#[cfg(target_os = "windows")]
mod hooks;
#[cfg(target_os = "linux")]
mod keymap;
#[cfg(target_os = "macos")]
mod layout;
#[cfg(target_os = "linux")]
mod libei;
#[cfg(any(target_os = "linux", windows))]
pub(crate) mod positions;
#[cfg(target_os = "windows")]
mod send_input;
#[cfg(target_os = "linux")]
mod spare_keys;
#[cfg(target_os = "macos")]
mod user;
#[cfg(target_os = "linux")]
mod virtual_input;

#[cfg(target_os = "macos")]
pub use events::Events;
#[cfg(target_os = "windows")]
pub use hooks::UserInput;
#[cfg(target_os = "linux")]
pub use keymap::Keymap;
#[cfg(target_os = "linux")]
pub use libei::Libei;
#[cfg(target_os = "windows")]
pub use send_input::Events;
#[cfg(target_os = "windows")]
pub use send_input::send_nothing;
#[cfg(target_os = "linux")]
pub use spare_keys::{Given, SpareKeys};
#[cfg(target_os = "macos")]
pub use user::UserInput;
#[cfg(target_os = "linux")]
pub use virtual_input::VirtualInput;

use cg_core::key_chord::KeyChord;
use cg_core::models::Point2D;

/// Linux input event codes, on every system.
pub const LEFT_BUTTON: u32 = 0x110;
pub const RIGHT_BUTTON: u32 = 0x111;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct InputError(pub String);

/// Whether a character goes to the desktop as text and not as a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextUse {
    /// The desktop takes it only as a key.
    #[default]
    Never,
    /// If the keyboard layout lacks it.
    MissingKeys,
    /// In any case, which keeps the order of a text and does not depend on Caps Lock.
    Always,
}

/// Sends input to the desktop. Each call is one event and returns at once.
pub trait Input: Send + Sync {
    /// Puts the pointer at a global screen point.
    fn move_to(&self, to: Point2D) -> Result<(), InputError>;
    fn button(&self, button: u32, pressed: bool) -> Result<(), InputError>;
    /// Scrolls by this many points: `y` down and `x` right are positive.
    fn scroll(&self, x: f64, y: f64) -> Result<(), InputError>;
    /// Whether some applications go a shorter way for a scroll than it says.
    fn scrolls_short(&self) -> bool {
        false
    }
    fn key(&self, key: u32, pressed: bool) -> Result<(), InputError>;
    /// The keys to hold for a chord on the user's keyboard layout, modifiers first. `None` if the
    /// layout has no such key.
    fn keys(&self, chord: &KeyChord) -> Option<Vec<u32>>;
    /// When to use [`Input::text`] for this character.
    fn text_use(&self, c: char) -> TextUse;
    /// Types text whatever the keyboard layout.
    fn text(&self, text: &str) -> Result<(), InputError>;
}
