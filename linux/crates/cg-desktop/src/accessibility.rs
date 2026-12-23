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

/// How many levels of a window are read, and how far up from a field the window is looked for. Web pages put
/// a control 15 levels below their window, or more. What keeps the reading short is `MAX_ELEMENTS`.
const MAX_DEPTH: usize = 60;
const MAX_CHILDREN: usize = 32;
const MAX_ELEMENTS: usize = 500;
