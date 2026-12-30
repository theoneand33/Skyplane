//! What can be asked of the desktop itself instead of a window: what plays, how loud it is, and how the window
//! in front lies there.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DesktopControl {
    Media(MediaControl),
    /// Of the window in front.
    Window(WindowChange),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MediaControl {
    Pause,
    Resume,
    Next,
    Previous,
    /// The volume of everything that sounds.
    VolumeUp,
    VolumeDown,
    Mute,
    Unmute,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WindowChange {
    Maximize,
    /// Back from being maximized.
    Restore,
    Minimize,
    Close,
}

impl DesktopControl {
    /// What it does, in words for the user.
    pub fn label(self) -> &'static str {
        match self {
            Self::Media(MediaControl::Pause) => "Pause what is playing",
            Self::Media(MediaControl::Resume) => "Resume playing",
            Self::Media(MediaControl::Next) => "Skip to the next track",
            Self::Media(MediaControl::Previous) => "Go to the previous track",
            Self::Media(MediaControl::VolumeUp) => "Turn the volume up",
            Self::Media(MediaControl::VolumeDown) => "Turn the volume down",
            Self::Media(MediaControl::Mute) => "Mute the sound",
            Self::Media(MediaControl::Unmute) => "Unmute the sound",
            Self::Window(WindowChange::Maximize) => "Maximize the window",
            Self::Window(WindowChange::Restore) => "Restore the window",
            Self::Window(WindowChange::Minimize) => "Minimize the window",
            Self::Window(WindowChange::Close) => "Close the window",
        }
    }
}
