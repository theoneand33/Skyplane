use super::name;
use crate::setup::ShortcutsSender;
use cg_desktop::hotkeys::{Edge, Hotkey, Keys};
use cg_ui::setup::Shortcut;
use cg_ui::shell::{GlobalKey, GlobalKeys};
use std::sync::{Arc, Mutex, PoisonError};
use tokio::sync::mpsc;
use tokio::time::Instant;

/// A shortcut, as Rune writes it and as the system shows it.
pub type WantedKey = (Hotkey, &'static str, &'static str);

/// What the interface needs to ask for the shortcuts once it is running.
pub fn wanted(keys: [WantedKey; 3], pressed: mpsc::UnboundedSender<(Hotkey, Edge)>, shortcuts: ShortcutsSender) -> GlobalKeys {
    let reported = Arc::new(Mutex::new(Keys::new(pressed)));
    let wanted = keys.map(|(key, keys, _)| {
        let reported = reported.clone();
        let changed = Box::new(move |is_down| {
            let mut reported = reported.lock().unwrap_or_else(PoisonError::into_inner);
            if is_down { reported.press(key, true, Instant::now()) } else { reported.release(key, Instant::now()) }
        });
        GlobalKey { keys, changed }
    });
    let granted = Box::new(move |given: Vec<usize>| {
        let shown = given.into_iter().map(|place| keys[place]);
        shortcuts.send(shown.map(|(key, _, keys)| Shortcut { name: name(key), keys: keys.into() }).collect());
    });
    GlobalKeys { wanted: wanted.into(), granted }
}
