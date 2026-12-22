//! What is on the desktop: screens, windows and the pointer.
//!
//! Wayland has no common way to ask for this, so every compositor gets the most telling one it has:
//!
//! | Compositor | Windows | Places | Pointer |
//! |---|---|---|---|
//! | [`KWin`] | a KWin script | yes | yes |
//! | [`Gnome`] | Cloudglide's extension for GNOME Shell | yes | yes |
//! | [`Sway`] | its own socket | yes | [`cursor`] |
//! | [`Hyprland`] | its own socket | yes | its own socket |
//! | [`Cosmic`] | the protocol of its panel | yes | [`cursor`] |
//! | Others: [`Toplevels`] | the protocol of task bars | no | [`cursor`] |
//!
//! Where that protocol is missing too, [`crate::local`] has further ways to follow the pointer.

mod cosmic;
mod gnome;
mod hyprland;
mod kwin;
mod reports;
mod sway;
mod tasks;
mod toplevels;

pub use cosmic::Cosmic;
pub use gnome::Gnome;
pub use hyprland::Hyprland;
pub use kwin::KWin;
pub use sway::Sway;
pub use toplevels::Toplevels;

use crate::wayland::cursor;
use async_trait::async_trait;
use cg_core::models::{DisplayDescriptor, Point2D, Rect2D};
use serde::Deserialize;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::watch;
use zbus::Connection;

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
        let is_front = |window: &&Window| Some(&window.id) == self.front.as_ref();
        let first_above =
            if self.hides_stacking { 0 } else { self.windows.iter().position(|window| is_front(&window)).unwrap_or(0) };
        let above = self.windows[first_above..].iter().filter(|window| !is_front(window));
        let covers = |front: &Window, window: &Window| match (window.content, front.content) {
            (Some(window), Some(front)) => window.overlaps(front),
            _ => true,
        };
        self.front().is_some_and(|front| above.clone().any(|window| covers(front, window)))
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

/// The pointer's place in global screen points, as it moves. `None` until it is first reported.
pub type Pointer = watch::Receiver<Option<Point2D>>;

/// A link to the compositor.
#[derive(Clone)]
pub struct Link {
    pub windows: Arc<dyn Windows>,
    /// `None` if the compositor does not tell it.
    pub pointer: Option<Pointer>,
    /// For each piece of text COSMIC changes the keymap of the application, which then loses some of a
    /// fast row of them.
    pub keys_first: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum LinkError {
    #[error("{}", gnome::NEEDS_EXTENSION)]
    NeedsExtension,
    #[error("This desktop does not tell programs which windows are open, so Cloudglide cannot control it.")]
    Unsupported,
    #[error("The desktop does not report its windows: {0}")]
    Bus(#[from] zbus::Error),
    #[error("The desktop does not report its windows: {0}")]
    Io(#[from] std::io::Error),
}

enum Compositor {
    KWin,
    Gnome,
    Hyprland(PathBuf),
    Sway(PathBuf),
    Other,
}

/// Which one runs this session.
async fn compositor(bus: &Connection) -> zbus::Result<Compositor> {
    // Its socket is there only within its own session, while a bus can outlive one.
    if let Some(folder) = hyprland::folder() {
        return Ok(Compositor::Hyprland(folder));
    }
    if let Some(socket) = std::env::var_os("SWAYSOCK").map(PathBuf::from).filter(|socket| socket.exists()) {
        return Ok(Compositor::Sway(socket));
    }
    let names = zbus::fdo::DBusProxy::new(bus).await?;
    for (name, compositor) in [(kwin::SERVICE, Compositor::KWin), (gnome::SERVICE, Compositor::Gnome)] {
        if names.name_has_owner(name.try_into()?).await? {
            return Ok(compositor);
        }
    }
    Ok(Compositor::Other)
}

/// Links to the compositor of this session. `bus` is the session bus.
pub async fn connect(bus: Connection) -> Result<Link, LinkError> {
    Ok(match compositor(&bus).await? {
        Compositor::KWin => {
            let kwin = KWin::connect(bus).await?;
            Link { pointer: Some(kwin.pointer()), windows: Arc::new(kwin), keys_first: false }
        }
        Compositor::Gnome => {
            let gnome = Gnome::connect(bus).await?;
            Link { pointer: Some(gnome.pointer()), windows: Arc::new(gnome), keys_first: false }
        }
        Compositor::Hyprland(folder) => Link {
            pointer: hyprland::pointer(folder.clone())?,
            windows: Arc::new(Hyprland::connect(folder).await?),
            keys_first: false,
        },
        Compositor::Sway(socket) => {
            Link { pointer: cursor::follow(cursor::UPRIGHT)?, windows: Arc::new(Sway::connect(socket).await?), keys_first: false }
        }
        Compositor::Other => {
            if let Some(cosmic) = Cosmic::connect().await? {
                Link { pointer: cursor::follow(cosmic::READING)?, windows: Arc::new(cosmic), keys_first: true }
            } else {
                Link {
                    pointer: cursor::follow(cursor::UPRIGHT)?,
                    windows: Arc::new(Toplevels::connect().await?),
                    keys_first: false,
                }
            }
        }
    })
}

/// Gives the keyboard back to the window the user was in before Cloudglide's own. `bus` is the session
/// bus.
pub async fn return_focus(bus: &Connection) -> zbus::Result<()> {
    match compositor(bus).await? {
        Compositor::KWin => kwin::return_focus(bus).await,
        // The others do that by themselves.
        _ => Ok(()),
    }
}
