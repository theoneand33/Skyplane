//! What plays on this computer, and how loud everything is.

#[cfg(target_os = "linux")]
mod mpris;
#[cfg(target_os = "linux")]
mod volume;

use crate::paused::PausedApps;
use async_trait::async_trait;
use cg_core::desktop_control::MediaControl;

#[derive(Debug, Clone, thiserror::Error)]
pub enum MediaError {
    #[error("{0}")]
    Unchanged(String),
    /// It may have been done all the same, so it must not be tried again.
    #[error("{0}")]
    Unclear(String),
}

#[async_trait]
pub trait Media: Send + Sync {
    /// Whether it is certain what `control` would change now. The players of `paused` applications do not count.
    async fn can(&self, control: MediaControl, paused: &PausedApps) -> bool;
    /// Does it and tells what was done.
    async fn control(&self, control: MediaControl, paused: &PausedApps) -> Result<String, MediaError>;
}

/// The players that tell the desktop about themselves, and the volume of the default output of PipeWire.
#[cfg(target_os = "linux")]
pub struct SystemMedia {
    bus: zbus::Connection,
}

#[cfg(target_os = "linux")]
impl SystemMedia {
    /// `bus` is the session bus.
    pub fn new(bus: zbus::Connection) -> Self {
        Self { bus }
    }
}

#[cfg(target_os = "linux")]
#[async_trait]
impl Media for SystemMedia {
    async fn can(&self, control: MediaControl, paused: &PausedApps) -> bool {
        use MediaControl::{Mute, Next, Pause, Previous, Resume, Unmute, VolumeDown, VolumeUp};
        match control {
            Pause | Resume | Next | Previous => mpris::meant(&self.bus, control, paused).await.is_some(),
            VolumeUp | VolumeDown | Mute | Unmute => volume::read().await.is_ok(),
        }
    }

    async fn control(&self, control: MediaControl, paused: &PausedApps) -> Result<String, MediaError> {
        use MediaControl::{Mute, Next, Pause, Previous, Resume, Unmute, VolumeDown, VolumeUp};
        match control {
            Pause | Resume | Next | Previous => mpris::control(&self.bus, control, paused).await,
            VolumeUp | VolumeDown | Mute | Unmute => volume::control(control).await,
        }
    }
}
