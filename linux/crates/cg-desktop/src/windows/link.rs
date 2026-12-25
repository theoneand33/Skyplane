//! Asks the compositor of this session for its windows.
//!
//! Wayland has no common way to do this, so every compositor gets the most telling one it has:
//!
//! | Compositor | Windows | Places | Pointer |
//! |---|---|---|---|
//! | [`KWin`] | a KWin script | yes | yes |
//! | [`Gnome`] | Skyplane's extension for GNOME Shell | yes | yes |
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

use super::{Desktop, Pointer, PointerPosition, Screen, Window, Windows, publish};
use crate::wayland::cursor;
use std::path::PathBuf;
use std::sync::Arc;
use zbus::Connection;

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
    #[error("This desktop does not tell programs which windows are open, so Skyplane cannot control it.")]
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
        Compositor::Hyprland(folder) => {
            let hyprland = Hyprland::connect(folder).await?;
            Link { pointer: Some(hyprland.pointer()), windows: Arc::new(hyprland), keys_first: false }
        }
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

/// Gives the keyboard back to the window the user was in before Skyplane's own. `bus` is the session
/// bus.
pub async fn return_focus(bus: &Connection) -> zbus::Result<()> {
    match compositor(bus).await? {
        Compositor::KWin => kwin::return_focus(bus).await,
        // The others do that by themselves.
        _ => Ok(()),
    }
}
