//! The microphone, as 16 kHz mono sound.

#[cfg(target_os = "macos")]
mod audio_queue;
mod listener;
#[cfg(target_os = "linux")]
mod pipewire;
#[cfg(windows)]
mod wasapi;

#[cfg(target_os = "macos")]
pub use audio_queue::Microphone;
pub use listener::Listener;
#[cfg(target_os = "linux")]
pub use pipewire::Microphone;
#[cfg(windows)]
pub use wasapi::Microphone;

use std::time::Duration;

/// The system starts sending sound well within this when there is a microphone.
const START_LIMIT: Duration = Duration::from_secs(3);

/// What to do when the user has closed the microphone to programs. Linux has no such setting.
const HOW_TO_ALLOW: &str = if cfg!(windows) {
    "Let desktop apps use the microphone in Settings, Privacy & security, Microphone."
} else {
    "Allow Skyplane in System Settings, Privacy & Security, Microphone."
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Unavailable {
    #[error("Microphone unavailable. Check your audio input.")]
    Missing,
    #[error("{HOW_TO_ALLOW}")]
    Refused,
}
