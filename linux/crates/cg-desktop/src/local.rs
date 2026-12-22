//! Opens the desktop of this session, whichever it is.

#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "linux")]
mod wayland;

#[cfg(target_os = "macos")]
pub use crate::windows::return_focus;
#[cfg(target_os = "macos")]
pub use mac::LocalDesktop;
#[cfg(target_os = "linux")]
pub use wayland::{LocalDesktop, dialog_closed, placed, return_focus};
