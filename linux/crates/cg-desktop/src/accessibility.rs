//! Reads the controls of the front window: through AT-SPI2 on Linux, the Accessibility API of macOS
//! and UI Automation on Windows.

#[cfg(target_os = "linux")]
mod atspi;
#[cfg(target_os = "macos")]
mod ax;
#[cfg(target_os = "linux")]
mod layout;
mod outline;
#[cfg(target_os = "windows")]
mod uia;

#[cfg(target_os = "linux")]
pub use atspi::AtSpi;
#[cfg(target_os = "macos")]
pub use ax::Ax;
#[cfg(target_os = "macos")]
pub(crate) use ax::{AxElement, window_at};
#[cfg(target_os = "linux")]
pub use layout::Layout;
pub use outline::{Element, lists, named, outline, popups, scroll_areas, shows_web, told};
#[cfg(target_os = "windows")]
pub use uia::Uia;

/// How many levels of a window are read, and how far up from a field the window is looked for. Web pages put
/// a control 15 levels below their window, or more. What keeps the reading short is `MAX_ELEMENTS`.
const MAX_DEPTH: usize = 60;
const MAX_CHILDREN: usize = 32;
const MAX_ELEMENTS: usize = 500;
