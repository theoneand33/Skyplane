//! The desktop may ask the user to accept or change the shortcuts the first time.

use super::{Debounce, Hotkey};
use ashpd::desktop::global_shortcuts::{Activated, BindShortcutsOptions, GlobalShortcuts, NewShortcut};
use ashpd::desktop::{CreateSessionOptions, Session};
use futures_util::{Stream, StreamExt};
use std::pin::Pin;

impl Hotkey {
    fn description(self) -> &'static str {
        match self {
            Self::Voice => "Start or stop listening",
            Self::Composer => "Open or close the text field",
            Self::Stop => "Stop Cloudglide",
        }
    }

    /// In the notation of the shortcuts specification.
    fn keys(self) -> &'static str {
        match self {
            Self::Voice => "CTRL+space",
            Self::Composer => "CTRL+SHIFT+j",
            Self::Stop => "CTRL+ALT+space",
        }
    }
}

/// The shortcuts, as long as it lives.
pub struct Hotkeys {
    presses: Pin<Box<dyn Stream<Item = Activated> + Send>>,
    debounce: Debounce,
    /// How to press each one, in the user's words for keys. Those that the desktop leaves to its own
    /// settings are not here.
    pub triggers: Vec<(Hotkey, String)>,
    _session: Session<GlobalShortcuts>,
}

impl Hotkeys {
    pub async fn bind() -> ashpd::Result<Self> {
        let portal = GlobalShortcuts::new().await?;
        let session = portal.create_session(CreateSessionOptions::default()).await?;
        let presses = Box::pin(portal.receive_activated().await?);
        let wanted = Hotkey::ALL.map(|key| NewShortcut::new(key.id(), key.description()).preferred_trigger(key.keys()));
        let bound = portal.bind_shortcuts(&session, &wanted, None, BindShortcutsOptions::default()).await?.response()?;
        let trigger = |shortcut: &ashpd::desktop::global_shortcuts::Shortcut| {
            let keys = shortcut.trigger_description();
            (!keys.is_empty()).then_some((Hotkey::from_id(shortcut.id())?, keys.to_owned()))
        };
        let triggers = bound.shortcuts().iter().filter_map(trigger).collect();
        Ok(Self { presses, debounce: Debounce::default(), triggers, _session: session })
    }

    /// The next press. `None` when the desktop has ended the shortcuts.
    pub async fn next(&mut self) -> Option<Hotkey> {
        loop {
            let press = self.presses.next().await?;
            if let Some(key) = Hotkey::from_id(press.shortcut_id())
                && self.debounce.accepts(key, press.timestamp())
            {
                return Some(key);
            }
        }
    }
}
