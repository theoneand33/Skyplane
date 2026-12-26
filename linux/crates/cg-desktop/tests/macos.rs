//! Uses the real desktop of macOS: it writes into TextEdit and looks at the result.
//!
//! It needs the permissions for Accessibility and Screen Recording, and takes the pointer and the
//! keyboard, so it runs only with `SKYPLANE_DESKTOP_TEST_DESKTOP` set to a folder, where it puts the pictures.

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    let Some(folder) = std::env::var_os("SKYPLANE_DESKTOP_TEST_DESKTOP") else {
        println!("skipped: SKYPLANE_DESKTOP_TEST_DESKTOP is not set");
        return;
    };
    // macOS gives some answers only on the main thread, which has to run its loop for that.
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| runtime.block_on(desktop::test(folder.into()))));
        std::process::exit(i32::from(result.is_err()));
    });
    desktop::run_main_loop();
}

#[cfg(target_os = "macos")]
mod desktop {
    use cg_core::key_chord::Modifier;
    use cg_core::models::{DesktopAction, DesktopActionKind as Kind, ScreenFrame};
    use cg_core::ports::{DesktopExecutor, ScreenCapture, Sharing, SharingEvent};
    use cg_core::text::fold;
    use cg_desktop::local::LocalDesktop;
    use cg_desktop::paused::PausedApps;
    use cg_desktop::session::SharedDesktop;
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
    use objc2_core_graphics::{CGEvent, CGEventTapLocation};
    use std::path::PathBuf;
    use std::time::{Duration, Instant};
    use tokio::time::{sleep, timeout};
    use tokio_util::sync::CancellationToken;

    const TEXT: &str = "Grüße, Señor 😀 1+1=2";
    const LOOK_LIMIT: Duration = Duration::from_secs(10);

    pub fn run_main_loop() {
        let app = NSApplication::sharedApplication(MainThreadMarker::new().unwrap());
        app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        app.run();
    }

    struct Test {
        desktop: SharedDesktop,
        folder: PathBuf,
    }

    impl Test {
        async fn look(&self, name: &str) -> ScreenFrame {
            let frame = self.desktop.fresh_frame().await.expect("a picture");
            std::fs::write(self.folder.join(format!("{name}.jpg")), &frame.jpeg).unwrap();
            println!("== {name}: {} \"{}\"\n{}", frame.frontmost_app_id, frame.window_title, frame.ax_summary);
            println!("   {} controls", frame.controls.as_ref().map_or(0, |controls| controls.named.len()));
            frame
        }

        /// Looks until it `shows` what it has to. An application that has just started is slow to describe its
        /// window, and a frame does not wait for that.
        async fn look_for(&self, name: &str, what: &str, shows: impl Fn(&ScreenFrame) -> bool) -> ScreenFrame {
            let deadline = Instant::now() + LOOK_LIMIT;
            loop {
                let frame = self.look(name).await;
                if shows(&frame) {
                    return frame;
                }
                assert!(Instant::now() < deadline, "{what}");
                sleep(Duration::from_millis(250)).await;
            }
        }

        async fn act(&self, action: DesktopAction, frame: &ScreenFrame) {
            let outcome = self.desktop.execute(&action, frame, &CancellationToken::new()).await.unwrap_or_else(|error| {
                let reported = self.desktop.pointer();
                let actual = CGEvent::location(CGEvent::new(None).as_deref());
                panic!("{error:?}, last pointer report {reported:?}, macOS position ({}, {})", actual.x, actual.y);
            });
            println!("-- {outcome:?}");
            sleep(Duration::from_millis(400)).await;
        }

        async fn press(&self, key: &str, modifiers: &[&str], frame: &ScreenFrame) {
            let modifiers = modifiers.iter().map(ToString::to_string).collect();
            self.act(DesktopAction { key: Some(key.into()), modifiers, ..DesktopAction::new(Kind::PressKey) }, frame).await;
        }

        async fn write(&self, text: &str, frame: &ScreenFrame) {
            self.act(DesktopAction { text: Some(text.into()), ..DesktopAction::new(Kind::TypeText) }, frame).await;
        }
    }

    pub async fn test(folder: PathBuf) {
        std::fs::create_dir_all(&folder).unwrap();
        let test = Test { desktop: SharedDesktop::new(LocalDesktop, PausedApps::default()), folder };
        test.desktop.start().await.expect("the desktop is shared");
        let start = test.look("start").await;
        assert!(start.image_width > 100 && !start.jpeg.is_empty());

        // An application starts, and an empty document gets a text.
        test.act(DesktopAction { app_name: Some("TextEdit".into()), ..DesktopAction::new(Kind::OpenApp) }, &start).await;
        test.press("n", &[Modifier::MAIN_NAME], &start).await;
        sleep(Duration::from_secs(1)).await;
        test.write(TEXT, &start).await;
        let written = test.look_for("written", "the text is in the window", |frame| frame.ax_summary.contains(TEXT)).await;
        assert_eq!(written.frontmost_app_id, "com.apple.TextEdit");
        assert_ne!(written.perceptual_hash, start.perceptual_hash, "the picture shows it");
        let field = |frame: &ScreenFrame| frame.ground.as_ref().and_then(|ground| ground.field.clone());
        let has_keys = field(&written).expect("the document has the keyboard");
        assert!(written.display.bounds.contains(has_keys.place.expect("it says where it is").center()));

        // On many layouts a plus needs Shift, which Command switches off. In TextEdit this makes text larger.
        test.press("plus", &["cmd"], &written).await;

        // Shortcuts select and replace it, which also shows that Command is held and released.
        test.press("a", &["cmd"], &written).await;
        test.write("b", &written).await;
        let replaced = test.look_for("replaced", "the field still has the keyboard", |frame| field(frame).is_some()).await;
        assert!(!replaced.ax_summary.contains(TEXT), "all of it was selected");
        assert_eq!(field(&replaced).map(|field| field.id), Some(has_keys.id), "it is still the same field");

        // The pointer opens a menu where the outline says it is.
        let controls = replaced.controls.clone().expect("every control of the window is known");
        let menu = controls.named.iter().find(|control| control.role == "menu" && fold(&control.label) == "format");
        let place = menu.and_then(|menu| menu.place).expect("the menu bar is there").center();
        let bounds = replaced.display.bounds;
        let scale = f64::from(replaced.image_width) / bounds.width;
        let (x, y) = (Some((place.x - bounds.x) * scale), Some((place.y - bounds.y) * scale));
        test.act(DesktopAction { x, y, ..DesktopAction::new(Kind::Click) }, &replaced).await;
        let is_open = |frame: &ScreenFrame| frame.ax_summary.contains("menu item \"Font\"");
        let opened = test.look_for("menu", "the menu is open", is_open).await;
        let popups = |frame: &ScreenFrame| frame.ground.as_ref().map(|ground| ground.popups);
        println!("menus and dialogs before and after it opened: {:?} {:?}", popups(&replaced), popups(&opened));
        test.press("escape", &[], &opened).await;

        // Only what the user does counts as taking over, and Skyplane's own events do not.
        test.write("c", &opened).await;
        assert!(timeout(Duration::from_millis(500), test.desktop.event()).await.is_err());
        let (event, ()) = tokio::join!(timeout(Duration::from_secs(3), test.desktop.event()), async {
            sleep(Duration::from_millis(200)).await;
            for pressed in [true, false] {
                let key = CGEvent::new_keyboard_event(None, 2, pressed);
                CGEvent::post(CGEventTapLocation::HIDEventTap, key.as_deref());
            }
        });
        assert_eq!(event, Ok(SharingEvent::UserTookOver));

        test.desktop.stop().await;
        assert!(test.desktop.latest_frame().await.is_err());
        println!("everything worked");
    }
}
