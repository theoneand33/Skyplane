pub use cg_desktop::identity::APP_ID;

use super::window_keys;
use crate::settings::SettingsFile;
use crate::setup::ShortcutsSender;
use cg_desktop::hotkeys::{Edge, Hotkey, Wanted};
use cg_desktop::local::{self, LocalDesktop};
use cg_ui::shell::GlobalKeys;
use std::future::ready;
use std::sync::Arc;
use tokio::sync::{mpsc, watch};

/// The application bundle has said everything already.
pub fn prepare() -> impl Future<Output = ()> {
    ready(())
}

/// The desktop to share. Nothing is held once nobody uses it.
pub fn desktop(_: &Arc<SettingsFile>, _: &watch::Receiver<Wanted>) -> (LocalDesktop, impl Future<Output = ()> + Send + use<>) {
    (LocalDesktop, ready(()))
}

/// A panel may always have the keyboard.
pub fn before_keys() {}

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
