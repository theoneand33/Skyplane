//! Global shortcuts. On Linux they come through [`Claims`], [`Hotkeys`] or [`receive`]; on macOS and
//! Windows the program's window asks for them.

#[cfg(target_os = "linux")]
mod claims;
mod keys;
#[cfg(target_os = "linux")]
mod portal;
#[cfg(any(target_os = "linux", windows))]
pub(crate) mod positions;
#[cfg(target_os = "linux")]
mod presses;

pub use cg_core::hotkey::{Hotkey, Wanted};
#[cfg(target_os = "linux")]
pub use claims::{Answer, Claims};
pub use keys::{Edge, Keys};
#[cfg(target_os = "linux")]
pub use portal::Hotkeys;
#[cfg(target_os = "linux")]
pub use presses::{press, receive, release};
