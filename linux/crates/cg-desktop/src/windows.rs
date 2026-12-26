//! What is on the desktop: screens, windows and the pointer.
//!
//! macOS answers this to everyone, see [`WindowServer`], and so does Windows, see [`WindowManager`]. For
//! Wayland see [`link`].

#[cfg(target_os = "linux")]
mod link;
#[cfg(target_os = "macos")]
mod pointer;
#[cfg(not(target_os = "linux"))]
mod polling;
#[cfg(target_os = "windows")]
mod win32;
#[cfg(target_os = "macos")]
mod window_server;

#[cfg(target_os = "linux")]
pub use link::*;
#[cfg(target_os = "macos")]
pub use pointer::follow as follow_pointer;
#[cfg(target_os = "windows")]
pub use win32::{WindowManager, return_focus};
#[cfg(target_os = "windows")]
pub(crate) use win32::{bounds, handle_of, is_own, monitors, popups_over, rect};
#[cfg(target_os = "macos")]
pub(crate) use window_server::rect;
#[cfg(target_os = "macos")]
pub use window_server::{WindowServer, return_focus};

use async_trait::async_trait;
use cg_core::desktop_control::WindowChange;
use cg_core::models::{DisplayDescriptor, Point2D, Rect2D};
use serde::Deserialize;
use tokio::sync::watch;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Window {
    /// The compositor's own id.
    pub id: String,
    /// The desktop file id, for example `org.kde.dolphin`, or else the window class.
    pub app_id: String,
    pub title: String,
    /// `None` if the compositor does not say.
    pub pid: Option<u32>,
    /// Where the application draws, without the title bar. In global screen points. `None` if the
    /// compositor does not say.
    pub content: Option<Rect2D>,
    /// Only Windows reports such windows. The others leave them out.
    #[serde(default)]
    pub is_minimized: bool,
}

impl Window {
    /// Whether a picture of `screen` can show a part of it. That another window lies over it does not count: that
    /// one can be translucent, leave the title bar free, or not be on top after all.
    pub fn may_be_on(&self, screen: Rect2D) -> bool {
        !self.is_minimized && self.content.is_none_or(|content| content.overlaps(screen))
    }
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
pub struct Desktop {
    pub screens: Vec<Screen>,
    /// The visible windows, the topmost one last.
    pub windows: Vec<Window>,
    /// Then the last window is the one that was used last, and any other can lie above it.
    #[serde(default)]
    pub hides_stacking: bool,
    /// The id of the window that gets the keys.
    pub front: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Screen {
    pub bounds: Rect2D,
    pub scale: f64,
    /// Only from Hyprland, whose portal names the shared screen and tells a wrong place of it.
    pub name: Option<String>,
}

impl Desktop {
    pub fn front(&self) -> Option<&Window> {
        let front = self.front.as_deref()?;
        self.windows.iter().find(|window| window.id == front)
    }

    /// Whether another window lies over a part of the front one, or could.
    pub fn front_is_covered(&self) -> bool {
        let covers = |front: &Window, window: &Window| match (window.content, front.content) {
            (Some(window), Some(front)) => window.overlaps(front),
            _ => true,
        };
        self.front().is_some_and(|front| self.above_front().any(|window| covers(front, window)))
    }

    /// Whether another window lies over the front one at `point`, or could.
    pub fn is_covered_at(&self, point: Point2D) -> bool {
        self.above_front().any(|window| window.content.is_none_or(|content| content.contains(point)))
    }

    /// The windows that lie above the front one, or could.
    fn above_front(&self) -> impl Iterator<Item = &Window> {
        let is_front = |window: &Window| Some(&window.id) == self.front.as_ref();
        let first = if self.hides_stacking { 0 } else { self.windows.iter().position(is_front).unwrap_or(0) };
        self.windows[first..].iter().filter(move |window| !is_front(window))
    }

    pub fn displays(&self) -> Vec<DisplayDescriptor> {
        let display = |(id, screen): (u32, &Screen)| DisplayDescriptor {
            id,
            bounds: screen.bounds,
            scale_factor: screen.scale,
            is_primary: id == 0,
        };
        (0..).zip(&self.screens).map(display).collect()
    }

    /// The display that shows `point`, or the first one.
    pub fn display_at(&self, point: Point2D) -> Option<DisplayDescriptor> {
        let displays = self.displays();
        let shows = |bounds: Rect2D| {
            (bounds.x..bounds.x + bounds.width).contains(&point.x) && (bounds.y..bounds.y + bounds.height).contains(&point.y)
        };
        displays.iter().find(|display| shows(display.bounds)).or(displays.first()).cloned()
    }
}

/// The smallest rectangle around all screens.
pub fn bounds_of(screens: &[Screen]) -> Rect2D {
    let around = |all: Rect2D, screen: Rect2D| {
        let (x, y) = (all.x.min(screen.x), all.y.min(screen.y));
        Rect2D::new(x, y, all.max_x().max(screen.max_x()) - x, all.max_y().max(screen.max_y()) - y)
    };
    screens.iter().map(|screen| screen.bounds).reduce(around).unwrap_or_default()
}

/// Reports the desktop as it changes. A closed channel means the reports have ended.
#[async_trait]
pub trait Windows: Send + Sync {
    fn desktop(&self) -> watch::Receiver<Desktop>;
    /// Asks for `window` to come to the front. The desktop report shows whether it did.
    async fn activate(&self, window: &Window);
    /// Whether [`Self::change`] does this here.
    fn can(&self, _change: WindowChange) -> bool {
        false
    }
    /// Asks for `window`, which is in front, to be changed. The desktop report shows whether it was.
    async fn change(&self, _window: &Window, _change: WindowChange) {}
    /// Whether this stands for the desktop itself, on which no window has the keys. Getting the keys back does
    /// not bring it over other windows.
    fn is_backdrop(&self, _window: &Window) -> bool {
        false
    }
    /// Leaves nothing behind in the compositor.
    async fn disconnect(&self) {}
}

/// Whether the reports go on. The last one says nothing about the desktop any more once they have ended.
pub(crate) fn still_reports(desktop: &watch::Receiver<Desktop>) -> bool {
    desktop.has_changed().is_ok()
}

/// Passes on a desktop that differs from the last one.
fn publish(reports: &watch::Sender<Desktop>, desktop: Desktop) {
    reports.send_if_modified(|reported| {
        let is_new = *reported != desktop;
        *reported = desktop;
        is_new
    });
}

/// Where the pointer is, in global screen points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointerPosition {
    pub at: Point2D,
    /// Total displacement from changes of focus. Keeping this with the position preserves user
    /// movement even when several reports arrive before the takeover watcher runs.
    pub warp_offset: (f64, f64),
}

impl PointerPosition {
    /// Position for comparing movement across focus changes.
    pub fn without_warps(self) -> Point2D {
        Point2D::new(self.at.x - self.warp_offset.0, self.at.y - self.warp_offset.1)
    }
}

/// Ordinary position reports have no known focus displacement.
impl From<Point2D> for PointerPosition {
    fn from(at: Point2D) -> Self {
        Self { at, warp_offset: (0.0, 0.0) }
    }
}

/// The pointer's place, as it moves. `None` until it is first reported.
pub type Pointer = watch::Receiver<Option<PointerPosition>>;
