//! Reads the controls of the front window: through AT-SPI2 on Linux, and the Accessibility API of macOS.

#[cfg(target_os = "linux")]
mod atspi;
#[cfg(target_os = "macos")]
mod ax;
mod outline;

#[cfg(target_os = "linux")]
pub use atspi::AtSpi;
#[cfg(target_os = "macos")]
pub use ax::Ax;
#[cfg(target_os = "macos")]
pub(crate) use ax::{AxElement, window_at};
pub use outline::{Element, lists, named, outline, popups};
