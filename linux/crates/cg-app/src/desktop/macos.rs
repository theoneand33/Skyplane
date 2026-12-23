use super::window_keys::{self, WantedKey};
use crate::settings::SettingsFile;
use crate::setup::ShortcutsSender;
use cg_desktop::hotkeys::{Edge, Hotkey};
use cg_desktop::local::{self, LocalDesktop};
use cg_ui::shell::GlobalKeys;
use std::future::ready;
use std::sync::Arc;
use tokio::sync::mpsc;

/// As in the application's Info.plist. The user's permissions belong to it.
pub const APP_ID: &str = "io.github.theoneand33.skyplane-desktop";

const KEYS: [WantedKey; 3] = [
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

/// A panel may always have the keyboard.
pub fn before_keys() {}

pub fn return_focus() {
    local::return_focus();
}

/// The interface asks for the shortcuts once it is running.
pub fn hotkeys(
    pressed: mpsc::UnboundedSender<(Hotkey, Edge)>,
    shortcuts: ShortcutsSender,
) -> (Option<GlobalKeys>, impl Future<Output = ()> + Send) {
    (Some(window_keys::wanted(KEYS, pressed, shortcuts)), ready(()))
}
