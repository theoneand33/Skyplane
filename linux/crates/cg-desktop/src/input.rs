//! Pointer and keyboard events.

mod keymap;
mod libei;
mod virtual_input;

pub use keymap::Keymap;
pub use libei::Libei;
pub use virtual_input::VirtualInput;

use cg_core::key_chord::KeyChord;
use cg_core::models::Point2D;

/// Linux input event codes.
pub const LEFT_BUTTON: u32 = 0x110;
pub const RIGHT_BUTTON: u32 = 0x111;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct InputError(pub String);

/// Sends input to the desktop. Each call is one event and returns at once.
pub trait Input: Send + Sync {
    /// Puts the pointer at a global screen point.
    fn move_to(&self, to: Point2D) -> Result<(), InputError>;
    fn button(&self, button: u32, pressed: bool) -> Result<(), InputError>;
    /// Scrolls by this many points: `y` down and `x` right are positive.
    fn scroll(&self, x: f64, y: f64) -> Result<(), InputError>;
    fn key(&self, key: u32, pressed: bool) -> Result<(), InputError>;
    /// The keys to hold for a chord on the user's keyboard layout, modifiers first. `None` if the
    /// layout has no such key.
    fn keys(&self, chord: &KeyChord) -> Option<Vec<u32>>;
    /// Whether [`Input::text`] works here.
    fn takes_text(&self) -> bool;
    /// Types text whatever the keyboard layout.
    fn text(&self, text: &str) -> Result<(), InputError>;
}
