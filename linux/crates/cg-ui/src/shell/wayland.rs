//! What the compositor offers to the bar.

use super::{ShellError, covering};
use crate::bar::Bar;
use rune::{Display, OverlayHandle, OverlayPlacement};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::{Connection, Dispatch, QueueHandle};

/// The height of GNOME's panel, which a window on XWayland cannot ask for.
const GNOME_PANEL: f32 = 32.0;

/// The part of a screen in which the bar can be.
pub fn bar_area(display: Option<&Display>, has_layers: bool) -> OverlayPlacement {
    covering(display, GNOME_PANEL, has_layers)
}

pub fn give_back_keys(bar: &OverlayHandle<Bar>) {
    bar.release_keys();
}

/// Whether the desktop can show the windows.
pub fn check() -> Result<(), ShellError> {
    if has_layers()? || std::env::var_os("DISPLAY").is_some_and(|display| !display.is_empty()) {
        return Ok(());
    }
    Err(ShellError::NoBar)
}

pub fn has_layers() -> Result<bool, ShellError> {
    struct Probe;
    impl Dispatch<WlRegistry, GlobalListContents> for Probe {
        fn event(
            _: &mut Self,
            _: &WlRegistry,
            _: wl_registry::Event,
            _: &GlobalListContents,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }
    let connection = Connection::connect_to_env().map_err(|_| ShellError::NoWayland)?;
    let (globals, _) = registry_queue_init::<Probe>(&connection).map_err(|_| ShellError::NoWayland)?;
    Ok(globals.contents().with_list(|list| list.iter().any(|global| global.interface == "zwlr_layer_shell_v1")))
}

/// Wayland has no way to ask for that.
pub fn hide_from_pictures<S: 'static>(_: &OverlayHandle<S>, _: bool) {}

pub fn units_per_point(_: &Display) -> f64 {
    1.0
}
