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

use crate::windows::Window;
use async_trait::async_trait;
use cg_core::controls::Controls;
use cg_core::coordinates::ImageMapping;
use cg_core::models::{Field, Rect2D};

/// What accessibility data tells about the front window.
#[async_trait]
pub trait Inspector: Send + Sync {
    /// Whether the user's keys go into a password field now.
    async fn password_has_focus(&self) -> bool;
    /// `picture` is what the model gets to see with it.
    async fn outline(&self, window: &Window, picture: ImageMapping<'_>) -> Outline;
    /// The [`Field::id`] of the text field that has the keyboard, and whether all of its text is selected. `None` if
    /// that is not known.
    async fn selection(&self) -> Option<(String, bool)> {
        None
    }
    /// Puts `text` in place of all that is in the text field with this [`Field::id`], if that has the keyboard. Returns
    /// all that was in it, once the field told that it holds just that. With `only_over`, nothing happens unless it held
    /// just that before.
    async fn replace_text(&self, _field: &str, _text: &str, _only_over: Option<&str>) -> Option<String> {
        None
    }
}

/// What a window consists of.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Outline {
    /// The controls, one per line, with their place in the picture.
    pub text: String,
    /// The places of what it tells about, in global screen points. `None` if it is not complete.
    pub told: Option<Vec<Rect2D>>,
    /// `None` if they may be those of another window.
    pub controls: Option<Controls>,
    /// Open dialogs and menus, as far as they could be read.
    pub popups: usize,
    pub lists: usize,
    /// The text field that has the keyboard. `None` if that is not certain.
    pub field: Option<Field>,
}

/// How many levels of a window are read, and how far up from a field the window is looked for. Web pages put
/// a control 15 levels below their window, or more. What keeps the reading short is `MAX_ELEMENTS`.
const MAX_DEPTH: usize = 60;
const MAX_CHILDREN: usize = 32;
const MAX_ELEMENTS: usize = 500;
