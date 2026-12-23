use super::window_keys;
use crate::settings::SettingsFile;
use crate::setup::ShortcutsSender;
use cg_desktop::hotkeys::{Edge, Hotkey, Wanted};
use cg_desktop::local::{self, LocalDesktop};
use cg_ui::shell::GlobalKeys;
use std::future::ready;
use std::sync::Arc;
use tokio::sync::{mpsc, watch};

/// The shortcut that the setup program puts into the Start menu has the same, which notifications need.
pub const APP_ID: &str = "io.github.theoneand33.Skyplane";

/// The setup program has said everything already.
pub fn prepare() -> impl Future<Output = ()> {
    ready(())
}

/// The desktop to share. Nothing is held once nobody uses it.
pub fn desktop(_: &Arc<SettingsFile>, own: &watch::Receiver<Wanted>) -> (LocalDesktop, impl Future<Output = ()> + Send + use<>) {
    (LocalDesktop::new(own.clone()), ready(()))
}

/// Windows gives the keyboard only to the program with the latest input.
pub fn before_keys() {
    local::send_nothing();
}

pub fn return_focus() {
    local::return_focus();
}

/// The interface asks for the shortcuts once it is running, and again when they change.
pub fn hotkeys(
    pressed: mpsc::UnboundedSender<(Hotkey, Edge)>,
    shortcuts: ShortcutsSender,
    wanted: watch::Receiver<Wanted>,
) -> (Option<GlobalKeys>, impl Future<Output = ()> + Send) {
    (Some(window_keys::follow(wanted, pressed, shortcuts)), ready(()))
}
