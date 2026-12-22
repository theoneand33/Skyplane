use super::ShellError;
use crate::bar::Bar;
use rune::{Display, OverlayHandle, OverlayPlacement};

/// macOS can always show the windows.
pub fn check() -> Result<(), ShellError> {
    Ok(())
}

/// Panels take the keys and stay on top as layers do.
pub fn has_layers() -> Result<bool, ShellError> {
    Ok(true)
}

/// macOS gives the keys back to the window that had them only when a panel leaves the screen, so the bar does
/// that for a moment.
pub fn give_back_keys(bar: &OverlayHandle<Bar>) {
    bar.hide();
    bar.after_hidden(|bar, _| bar.restore());
}

/// The part of a screen that the menu bar and the Dock leave free. Needs the main thread.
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
