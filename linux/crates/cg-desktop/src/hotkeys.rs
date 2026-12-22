//! Global shortcuts. KDE asks the user to accept or change them the first time.

use ashpd::desktop::global_shortcuts::{Activated, BindShortcutsOptions, GlobalShortcuts, NewShortcut};
use ashpd::desktop::{CreateSessionOptions, Session};
use futures_util::{Stream, StreamExt};
use std::pin::Pin;
use std::time::Duration;

/// A second press of the same shortcut within this time is a bounce.
const DEBOUNCE: Duration = Duration::from_millis(180);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Hotkey {
    /// Starts and stops listening.
    Voice,
    /// Opens and closes the text field.
    Composer,
    /// Stops everything at once.
    Stop,
}

impl Hotkey {
    pub const ALL: [Self; 3] = [Self::Voice, Self::Composer, Self::Stop];

    fn id(self) -> &'static str {
        match self {
            Self::Voice => "voice",
            Self::Composer => "composer",
            Self::Stop => "stop",
        }
    }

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

    fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|key| key.id() == id)
    }
}

/// The shortcuts, as long as it lives.
pub struct Hotkeys {
    presses: Pin<Box<dyn Stream<Item = Activated> + Send>>,
    debounce: Debounce,
    /// How to press each one, in the user's words for keys.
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
            Some((Hotkey::from_id(shortcut.id())?, shortcut.trigger_description().to_owned()))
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

/// Drops presses that follow another of the same shortcut too closely.
#[derive(Debug, Default)]
pub struct Debounce(Vec<(Hotkey, Duration)>);

impl Debounce {
    /// `at` is on any clock that only moves forward.
    pub fn accepts(&mut self, key: Hotkey, at: Duration) -> bool {
        let last = self.0.iter().find(|(pressed, _)| *pressed == key).map(|(_, at)| *at);
        if last.is_some_and(|last| at.saturating_sub(last) < DEBOUNCE) {
            return false;
        }
        self.0.retain(|(pressed, _)| *pressed != key);
        self.0.push((key, at));
        true
    }
}
