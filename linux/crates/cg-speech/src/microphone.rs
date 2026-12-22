//! The microphone, as 16 kHz mono sound.

#[cfg(target_os = "macos")]
mod audio_queue;
mod listener;
#[cfg(target_os = "linux")]
mod pipewire;

#[cfg(target_os = "macos")]
pub use audio_queue::Microphone;
pub use listener::Listener;
#[cfg(target_os = "linux")]
pub use pipewire::Microphone;

use std::time::Duration;

/// The system starts sending sound well within this when there is a microphone.
const START_LIMIT: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Unavailable {
    #[error("Microphone unavailable. Check your audio input.")]
    Missing,
    /// Only macOS lets the user keep it from a program.
    #[error("Allow Cloudglide in System Settings, Privacy & Security, Microphone.")]
    Refused,
}
