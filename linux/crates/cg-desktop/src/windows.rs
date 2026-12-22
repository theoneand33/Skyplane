//! What is on the desktop: screens, windows and the pointer.

mod kwin;

pub use kwin::{KWin, return_focus};

use async_trait::async_trait;
use cg_core::models::{DisplayDescriptor, Point2D, Rect2D};
use serde::Deserialize;
use tokio::sync::watch;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Window {
    /// KWin's own id.
    pub id: String,
    /// The desktop file id, for example `org.kde.dolphin`, or else the window class.
    pub app_id: String,
    pub title: String,
    pub pid: u32,
    /// Where the application draws, without the title bar. In global screen points.
    pub content: Rect2D,
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
pub struct Desktop {
    pub screens: Vec<Screen>,
    /// The visible windows, the topmost one last.
    pub windows: Vec<Window>,
    /// The id of the window that gets the keys.
    pub front: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Screen {
    pub bounds: Rect2D,
    pub scale: f64,
}

impl Desktop {
    pub fn front(&self) -> Option<&Window> {
        let front = self.front.as_deref()?;
        self.windows.iter().find(|window| window.id == front)
    }

    /// Whether another window lies over a part of the front one.
    pub fn front_is_covered(&self) -> bool {
        let above = self.windows.iter().rev().take_while(|window| Some(&window.id) != self.front.as_ref());
        self.front().is_some_and(|front| above.into_iter().any(|window| window.content.overlaps(front.content)))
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

/// Reports the desktop as it changes. A closed channel means the reports have ended.
#[async_trait]
pub trait Windows: Send + Sync {
    fn desktop(&self) -> watch::Receiver<Desktop>;
    /// The pointer's place in global screen points. `None` until it first moves or is reported.
    fn pointer(&self) -> watch::Receiver<Option<Point2D>>;
    /// Asks for `window` to come to the front. The desktop report shows whether it did.
    async fn activate(&self, window: &Window);
}
