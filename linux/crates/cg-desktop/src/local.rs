//! Opens the desktop of this session, whichever it is.

#[cfg(target_os = "macos")]
mod mac;
#[cfg(not(target_os = "linux"))]
mod shared;
#[cfg(target_os = "linux")]
mod wayland;
#[cfg(target_os = "windows")]
mod win32;

#[cfg(target_os = "windows")]
pub use crate::input::send_nothing;
#[cfg(not(target_os = "linux"))]
pub use crate::windows::return_focus;
#[cfg(target_os = "macos")]
pub use mac::LocalDesktop;
#[cfg(target_os = "linux")]
pub use wayland::{LocalDesktop, dialog_closed, placed, return_focus};
#[cfg(target_os = "windows")]
pub use win32::LocalDesktop;

#[cfg(not(target_os = "linux"))]
use shared::{Shared, failed};
