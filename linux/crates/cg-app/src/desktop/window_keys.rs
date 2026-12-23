use super::changeable;
use crate::setup::ShortcutsSender;
use cg_desktop::hotkeys::{Edge, Hotkey, Keys, Wanted};
use cg_ui::shell::{Answer, GlobalKeys};
use std::sync::{Arc, Mutex, PoisonError};
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

/// What the interface needs to ask for the shortcuts, now and whenever the user changes them.
pub fn follow(
    wanted: watch::Receiver<Wanted>,
    pressed: mpsc::UnboundedSender<(Hotkey, Edge)>,
    shortcuts: ShortcutsSender,
) -> GlobalKeys {
    let reported = Mutex::new(Keys::new(pressed));
    let changed = Arc::new(move |key, is_down| {
        let mut reported = reported.lock().unwrap_or_else(PoisonError::into_inner);
        if is_down { reported.press(key, true, Instant::now()) } else { reported.release(key, Instant::now()) }
    });
    let answered = Box::new(move |answers: Vec<Answer>| {
        let shown = answers.into_iter().map(|answer| changeable(answer.key, answer.keys, answer.shown, answer.is_granted));
        shortcuts.send(shown.collect());
    });
    GlobalKeys { wanted, changed, answered }
}
