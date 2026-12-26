//! Uses the real desktop of Windows: it writes into Notepad and looks at the result.
//!
//! It takes the pointer and the keyboard, so it runs only with `SKYPLANE_DESKTOP_TEST_DESKTOP` set to a folder,
//! where it puts the pictures.

#[cfg(not(target_os = "windows"))]
fn main() {}

#[cfg(target_os = "windows")]
fn main() {
    let Some(folder) = std::env::var_os("SKYPLANE_DESKTOP_TEST_DESKTOP") else {
        println!("skipped: SKYPLANE_DESKTOP_TEST_DESKTOP is not set");
        return;
    };
    tokio::runtime::Runtime::new().unwrap().block_on(desktop::test(folder.into()));
}

#[cfg(target_os = "windows")]
mod desktop {
    use cg_core::controls::Control;
    use cg_core::models::{DesktopAction, DesktopActionKind as Kind, ScreenFrame};
    use cg_core::ports::{DesktopExecutor, ScreenCapture, Sharing, SharingEvent};
    use cg_core::text::fold;
    use cg_desktop::hotkeys::Hotkey;
    use cg_desktop::local::LocalDesktop;
    use cg_desktop::paused::PausedApps;
    use cg_desktop::session::SharedDesktop;
    use std::path::PathBuf;
    use std::time::Duration;
    use tokio::sync::watch;
    use tokio::time::{sleep, timeout};
    use tokio_util::sync::CancellationToken;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY, VK_CONTROL, VK_F8, VK_F9,
    };

    const TEXT: &str = "Grüße, Señor 😀 1+1=2";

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

        async fn act(&self, action: DesktopAction, frame: &ScreenFrame) {
            let outcome = self.desktop.execute(&action, frame, &CancellationToken::new()).await;
            println!("-- {:?}", outcome.expect("the action works"));
            sleep(Duration::from_millis(400)).await;
        }

        async fn press(&self, key: &str, modifiers: &[&str], frame: &ScreenFrame) {
            let modifiers = modifiers.iter().map(ToString::to_string).collect();
            self.act(DesktopAction { key: Some(key.into()), modifiers, ..DesktopAction::new(Kind::PressKey) }, frame).await;
        }

        async fn write(&self, text: &str, frame: &ScreenFrame) {
            self.act(DesktopAction { text: Some(text.into()), ..DesktopAction::new(Kind::TypeText) }, frame).await;
        }

        async fn click(&self, control: &Control, frame: &ScreenFrame) {
            let place = control.place.expect("it is on the screen").center();
            let bounds = frame.display.bounds;
            let scale = f64::from(frame.image_width) / bounds.width;
            let (x, y) = (Some((place.x - bounds.x) * scale), Some((place.y - bounds.y) * scale));
            self.act(DesktopAction { x, y, ..DesktopAction::new(Kind::Click) }, frame).await;
        }

        /// Whether Skyplane notices that the user takes over while `act` happens.
        async fn is_taken_over(&self, act: impl Future<Output = ()>) -> bool {
            let (event, ()) = tokio::join!(timeout(Duration::from_secs(2), self.desktop.event()), async {
                sleep(Duration::from_millis(200)).await;
                act.await;
            });
            event == Ok(SharingEvent::UserTookOver)
        }
    }

    /// What another program or a device would send.
    #[allow(unsafe_code)]
    async fn press_as_user(keys: &[VIRTUAL_KEY]) {
        let event = |key: VIRTUAL_KEY, is_released: bool| {
            let flags = if is_released { KEYEVENTF_KEYUP } else { Default::default() };
            let ki = KEYBDINPUT { wVk: key, dwFlags: flags, ..Default::default() };
            INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } }
        };
        let events: Vec<INPUT> =
            keys.iter().map(|key| event(*key, false)).chain(keys.iter().rev().map(|key| event(*key, true))).collect();
        // SAFETY: the events are complete, and their size is right.
        assert_eq!(unsafe { SendInput(&events, size_of::<INPUT>() as i32) }, events.len() as u32);
    }

    pub async fn test(folder: PathBuf) {
        std::fs::create_dir_all(&folder).unwrap();
        let (_, own) = watch::channel(vec![(Hotkey::Voice, "ctrl+f8".into())]);
        let test = Test { desktop: SharedDesktop::new(LocalDesktop::new(own), PausedApps::default()), folder };
        test.desktop.start().await.expect("the desktop is shared");
        let start = test.look("start").await;
        assert!(start.image_width > 100 && !start.jpeg.is_empty());

        // An application starts, and its empty document gets a text.
        test.act(DesktopAction { app_name: Some("Notepad".into()), ..DesktopAction::new(Kind::OpenApp) }, &start).await;
        sleep(Duration::from_secs(2)).await;
        test.write(TEXT, &start).await;
        let written = test.look("written").await;
        assert!(written.frontmost_app_id.to_lowercase().contains("notepad"));
        assert_eq!(written.frontmost_app, "Notepad");
        assert!(written.ax_summary.contains(TEXT), "the text is in the window");
        assert_ne!(written.perceptual_hash, start.perceptual_hash, "the picture shows it");
        let field = |frame: &ScreenFrame| frame.ground.as_ref().and_then(|ground| ground.field.clone());
        let has_keys = field(&written).expect("the document has the keyboard");
        assert!(written.display.bounds.contains(has_keys.place.expect("it says where it is").center()));

        // Shortcuts select and replace it, which also shows that Ctrl is held and released.
        test.press("a", &["ctrl"], &written).await;
        test.write("b", &written).await;
        let replaced = test.look("replaced").await;
        assert!(!replaced.ax_summary.contains(TEXT), "all of it was selected");
        assert_eq!(field(&replaced).map(|field| field.id), Some(has_keys.id), "it is still the same field");

        // The pointer opens a menu where the outline says it is.
        let controls = replaced.controls.clone().expect("every control of the window is known");
        let menu = controls.named.iter().find(|control| control.role == "menu item" && fold(&control.label) == "edit");
        let menu = menu.expect("the menu bar is there");
        assert!(menu.is_reachable, "nothing seems to cover it");
        test.click(menu, &replaced).await;
        let opened = test.look("menu").await;
        assert!(opened.ax_summary.contains("Select All") || opened.ax_summary.contains("Select all"), "the menu is open");
        let popups = |frame: &ScreenFrame| frame.ground.as_ref().map(|ground| ground.popups);
        println!("menus and dialogs before and after it opened: {:?} {:?}", popups(&replaced), popups(&opened));
        assert!(popups(&opened) > popups(&replaced));
        test.press("escape", &[], &opened).await;
        test.press("escape", &[], &opened).await;

        // Only what the user does counts as taking over: neither Skyplane's own events do, nor its shortcuts.
        assert!(!test.is_taken_over(test.write("c", &opened)).await);
        assert!(!test.is_taken_over(press_as_user(&[VK_CONTROL, VK_F8])).await);
        assert!(test.is_taken_over(press_as_user(&[VK_F9])).await);

        test.desktop.stop().await;
        assert!(test.desktop.latest_frame().await.is_err());
        println!("everything worked");
    }
}
