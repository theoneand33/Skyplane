use super::ShellError;
use crate::bar::Bar;
use rune::{Display, OverlayHandle, OverlayPlacement};

/// Both systems can always show the windows.
pub fn check() -> Result<(), ShellError> {
    Ok(())
}

/// Panels take the keys and stay on top as layers do.
pub fn has_layers() -> Result<bool, ShellError> {
    Ok(true)
}

/// macOS gives the keys back to the window that had them only when a panel leaves the screen, so the bar does
/// that for a moment.
#[cfg(target_os = "macos")]
pub fn give_back_keys(bar: &OverlayHandle<Bar>) {
    bar.hide();
    bar.after_hidden(|bar, _| bar.restore());
}

/// Windows gives the keys to a window that asks for them, which the program does for the one that is next:
/// see [`crate::setup::SetupOrder::ReturnFocus`].
#[cfg(target_os = "windows")]
pub fn give_back_keys(_: &OverlayHandle<Bar>) {}

/// The pictures of macOS are taken without the windows of Skyplane.
#[cfg(target_os = "macos")]
pub fn hide_from_pictures<S: 'static>(_: &OverlayHandle<S>, _: bool) {}

/// On Windows a window itself has to say that it is in no picture. While nothing is shared it can be in the
/// user's own.
#[cfg(target_os = "windows")]
pub fn hide_from_pictures<S: 'static>(window: &OverlayHandle<S>, is_hidden: bool) {
    window.set_exclude_from_capture(is_hidden);
}

/// macOS counts in points everywhere, and Windows in pixels.
pub fn units_per_point(display: &Display) -> f64 {
    if cfg!(target_os = "windows") { display.scale } else { 1.0 }
}

/// The part of a screen that the menu bar and the Dock, or the taskbar, leave free. macOS tells it only on the
/// main thread.
pub fn bar_area(display: Option<&Display>, _: bool) -> OverlayPlacement {
    let Some(display) = display else { return OverlayPlacement::FullScreen };
    let ((x, y), (width, height)) = display.work_area();
    let points = |pixels: f64| (pixels / display.scale) as f32;
    OverlayPlacement::Rect {
        x: points(f64::from(x - display.position.0)),
        y: points(f64::from(y - display.position.1)),
        width: points(width.into()),
        height: points(height.into()),
    }
}
