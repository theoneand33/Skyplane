use super::show;
use crate::Failure;
use cg_core::clock::monotonic_ms;
use cg_core::coordinates::ImageMapping;
use cg_core::models::{DisplayDescriptor, Rect2D};
use cg_desktop::accessibility::AtSpi;
use cg_desktop::capture::{Inspector, Outline};
use cg_desktop::windows::Window;

/// Reads the controls of a window that is open now, again and again. Needs a session with AT-SPI.
pub async fn outline(pid: u32, title: String, runs: usize, shows: bool) -> Result<(), Failure> {
    let inspector = AtSpi::connect().await?;
    let content = Rect2D::new(0.0, 0.0, 1920.0, 1080.0);
    let display = DisplayDescriptor { id: 0, bounds: content, scale_factor: 1.0, is_primary: true };
    // As it is, so that the places are the window's own.
    let picture = ImageMapping { image_width: 1920, image_height: 1080, display: &display };
    let window =
        Window { id: String::new(), app_id: String::new(), title, pid: Some(pid), content: Some(content), is_minimized: false };
    let (mut outlines, mut checks, mut seen) = (Vec::new(), Vec::new(), Outline::default());
    for _ in 0..runs {
        let start = monotonic_ms();
        let now = inspector.outline(&window, picture).await;
        outlines.push(monotonic_ms() - start);
        if shows && (now.popups, &now.field) != (seen.popups, &seen.field) {
            println!("{} dialogs and menus, the keyboard is in {:?}", now.popups, now.field);
        }
        seen = now;
        let start = monotonic_ms();
        inspector.password_has_focus().await;
        checks.push(monotonic_ms() - start);
    }
    println!("{:<40}{:>9}{:>9}", "stage (ms)", "median", "p90");
    show(&format!("read {} controls", seen.text.lines().count()), &outlines);
    show("ask for a password field", &checks);
    if shows {
        println!("{}\n{:#?}", seen.text, seen.controls);
    }
    Ok(())
}
