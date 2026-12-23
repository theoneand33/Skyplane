use super::name;
use crate::settings::SettingsFile;
use crate::setup::ShortcutsSender;
use cg_core::clock::monotonic_ms;
use cg_desktop::hotkeys::{Debounce, Hotkey};
use cg_desktop::local::{self, LocalDesktop};
use cg_ui::setup::Shortcut;
use cg_ui::shell::{GlobalKey, GlobalKeys};
use std::future::ready;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::sync::mpsc;

/// As in the application's Info.plist. The user's permissions belong to it.
pub const APP_ID: &str = "io.github.theoneand33.skyplane-desktop";

/// The shortcuts, as Rune writes them and as macOS shows them.
const KEYS: [(Hotkey, &str, &str); 3] = [
    (Hotkey::Voice, "ctrl+space", "⌃Space"),
    (Hotkey::Composer, "cmd+shift+j", "⇧⌘J"),
    (Hotkey::Stop, "ctrl+alt+space", "⌃⌥Space"),
];

/// The application bundle has said everything already.
pub fn prepare() -> impl Future<Output = ()> {
    ready(())
}

/// The desktop to share. Nothing is held once nobody uses it.
pub fn desktop(_: &Arc<SettingsFile>) -> (LocalDesktop, impl Future<Output = ()> + Send + use<>) {
    (LocalDesktop, ready(()))
}

pub fn return_focus() {
    local::return_focus();
}

/// The interface asks for the shortcuts once it is running.
pub fn hotkeys(
    pressed: mpsc::UnboundedSender<Hotkey>,
    shortcuts: ShortcutsSender,
) -> (Option<GlobalKeys>, impl Future<Output = ()> + Send) {
    let bounces = Arc::new(Mutex::new(Debounce::default()));
    let wanted = KEYS.map(|(key, keys, _)| {
        let (pressed, bounces) = (pressed.clone(), bounces.clone());
        let pressed = Box::new(move || {
            let now = Duration::from_secs_f64(monotonic_ms() / 1000.0);
            if bounces.lock().unwrap_or_else(PoisonError::into_inner).accepts(key, now) {
                // Nobody listens while the program ends.
                let _ = pressed.send(key);
            }
        });
        GlobalKey { keys, pressed }
    });
    let granted = Box::new(move |given: Vec<usize>| {
        let shown = given.into_iter().map(|place| KEYS[place]);
        shortcuts.send(shown.map(|(key, _, keys)| Shortcut { name: name(key), keys: keys.into() }).collect());
    });
    (Some(GlobalKeys { wanted: wanted.into(), granted }), ready(()))
}
