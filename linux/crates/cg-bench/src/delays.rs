//! The delays that are not Skyplane's: what the stand-ins take, and when they took it. Those of
//! the model, the voice, the outline, the player, the volume and the window were measured, see `performance.md`. The rest is assumed.

use cg_core::clock::monotonic_ms;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

/// How much longer the first answer of a new Claude Code process takes.
pub const MODEL_START: Duration = Duration::from_millis(1_700);
/// From the question to the first piece of the answer.
pub const FIRST_TOKEN: Duration = Duration::from_millis(660);
/// The same for a question with a picture.
pub const FIRST_TOKEN_SEEING: Duration = Duration::from_millis(1_250);
/// For each [`TOKEN_CHARS`] characters of the answer.
pub const TOKEN: Duration = Duration::from_millis(7);
pub const TOKEN_CHARS: usize = 3;
/// Speech recognition of a short sentence.
pub const TRANSCRIPTION: Duration = Duration::from_millis(240);
/// Reading the controls of a window.
pub const OUTLINE: Duration = Duration::from_millis(6);
/// Asking a field what is selected in it.
pub const SELECTION_CHECK: Duration = Duration::from_millis(1);
/// From the end of "select all" until the field tells that all of it is selected. Measured, see `performance.md`.
pub const SELECTED: Duration = Duration::from_millis(2);
/// Giving a field a new text and asking for it again. Measured, see `performance.md`.
pub const SET_TEXT: Duration = Duration::from_millis(6);
/// Asking a password field whether it has the keyboard.
pub const PASSWORD_CHECK: Duration = Duration::ZERO;
/// From an event to KWin's report of the pointer.
pub const POINTER_REPORT: Duration = Duration::from_millis(5);
/// From a click to the application's first change on the screen, and how long it goes on changing.
pub const REACTION: Duration = Duration::from_millis(60);
pub const ANIMATION: Duration = Duration::from_millis(150);

/// Asking a player over D-Bus, once to find it and once more to tell it.
pub const PLAYER: Duration = Duration::from_millis(4);
/// The same for the volume, with a program for each question.
pub const VOLUME: Duration = Duration::from_millis(25);
/// From asking KWin to change a window to its report of that.
pub const WINDOW_CHANGE: Duration = Duration::from_millis(35);

static TAKEN: Mutex<Vec<(f64, f64)>> = Mutex::new(Vec::new());

/// Waits, and remembers when.
pub async fn take(delay: Duration) {
    let start = monotonic_ms();
    tokio::time::sleep(delay).await;
    note(start, monotonic_ms());
}

pub fn note(start: f64, end: f64) {
    TAKEN.lock().unwrap_or_else(PoisonError::into_inner).push((start, end));
}

/// The delays since the last call, as times on [`monotonic_ms`].
pub fn drain() -> Vec<(f64, f64)> {
    std::mem::take(&mut *TAKEN.lock().unwrap_or_else(PoisonError::into_inner))
}
