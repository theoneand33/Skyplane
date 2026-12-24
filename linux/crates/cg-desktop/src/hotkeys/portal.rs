//! The desktop may ask the user to accept or change the shortcuts the first time.

use super::{Hotkey, Keys};
use ashpd::desktop::global_shortcuts::{BindShortcutsOptions, GlobalShortcuts, NewShortcut};
use ashpd::desktop::{CreateSessionOptions, Session};
use futures_util::{Stream, StreamExt, stream};
use std::pin::Pin;
use tokio::time::Instant;

/// What it does, for the desktop's own settings.
pub(super) fn description(key: Hotkey) -> &'static str {
    match key {
        Hotkey::Voice => "Talk: tap to start or stop listening, or hold and speak",
        Hotkey::Composer => "Open or close the text field",
        Hotkey::Stop => "Stop Skyplane",
        Hotkey::Repeat => "Repeat the last instruction",
    }
}

/// The keys in the notation of the shortcuts specification.
fn trigger(key: Hotkey) -> String {
    let keys = key.default_keys();
    keys.rsplit_once('+').map_or_else(|| keys.into(), |(held, key)| format!("{}+{key}", held.to_uppercase()))
}

/// The shortcuts, as long as it lives.
pub struct Hotkeys {
    /// The id of each shortcut that goes down or, if false, up.
    changes: Pin<Box<dyn Stream<Item = (String, bool)> + Send>>,
    /// How to press each one, in the user's words for keys. Those that the desktop leaves to its own
    /// settings are not here.
    pub triggers: Vec<(Hotkey, String)>,
    _session: Session<GlobalShortcuts>,
}

impl Hotkeys {
    pub async fn bind() -> ashpd::Result<Self> {
        let portal = GlobalShortcuts::new().await?;
        let session = portal.create_session(CreateSessionOptions::default()).await?;
        let pressed = portal.receive_activated().await?.map(|press| (press.shortcut_id().to_owned(), true));
        let released = portal.receive_deactivated().await?.map(|release| (release.shortcut_id().to_owned(), false));
        // Presses first: of two that wait together, the release came later.
        let changes = Box::pin(stream::select_with_strategy(pressed, released, |(): &mut ()| stream::PollNext::Left));
        let wanted = Hotkey::ALL.map(|key| NewShortcut::new(key.id(), description(key)).preferred_trigger(trigger(key).as_str()));
        let bound = portal.bind_shortcuts(&session, &wanted, None, BindShortcutsOptions::default()).await?.response()?;
        let trigger = |shortcut: &ashpd::desktop::global_shortcuts::Shortcut| {
            let keys = shortcut.trigger_description();
            (!keys.is_empty()).then_some((Hotkey::from_id(shortcut.id())?, keys.to_owned()))
        };
        let triggers = bound.shortcuts().iter().filter_map(trigger).collect();
        Ok(Self { changes, triggers, _session: session })
    }

    /// Passes on the shortcuts to `keys` until the desktop ends them.
    pub async fn follow(&mut self, keys: &mut Keys) {
        while let Some((id, is_down)) = self.changes.next().await {
            match Hotkey::from_id(&id) {
                // The portals' own times are of no use: KDE gives none, and Hyprland's gives seconds as if they
                // were milliseconds. Every portal reports releases; KDE before Plasma 6.8.4 does so when any key goes up.
                Some(key) if is_down => keys.press(key, true, Instant::now()),
                Some(key) => keys.release(key, Instant::now()),
                None => {}
            }
        }
    }
}
