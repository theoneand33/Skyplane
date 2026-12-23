use super::window_keys::{self, WantedKey};
use crate::settings::SettingsFile;
use crate::setup::ShortcutsSender;
use cg_core::key_chord::KeyChord;
use cg_desktop::hotkeys::{Edge, Hotkey};
use cg_desktop::local::{self, LocalDesktop};
use cg_ui::shell::GlobalKeys;
use std::future::ready;
use std::sync::Arc;
use tokio::sync::mpsc;

/// The shortcut that the setup program puts into the Start menu has the same, which notifications need.
pub const APP_ID: &str = "io.github.theoneand33.Skyplane";

const KEYS: [WantedKey; 3] = [
    (Hotkey::Voice, "ctrl+space", "Ctrl+Space"),
    (Hotkey::Composer, "ctrl+shift+j", "Ctrl+Shift+J"),
    (Hotkey::Stop, "ctrl+alt+space", "Ctrl+Alt+Space"),
];

/// The setup program has said everything already.
pub fn prepare() -> impl Future<Output = ()> {
    ready(())
}

/// The desktop to share. Nothing is held once nobody uses it.
pub fn desktop(_: &Arc<SettingsFile>) -> (LocalDesktop, impl Future<Output = ()> + Send + use<>) {
    let own = KEYS.iter().filter_map(|(_, keys, _)| KeyChord::parse(keys, &[]));
    (LocalDesktop::new(own.collect()), ready(()))
}

/// Windows gives the keyboard only to the program with the latest input.
pub fn before_keys() {
    local::send_nothing();
}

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
