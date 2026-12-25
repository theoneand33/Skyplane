//! The keys of the global shortcuts, where Skyplane chooses them and not the desktop.
//!
//! Who asks the system for them follows [`Shortcuts::wanted`] and tells the setup what was granted. New keys are
//! kept only once the system has given them.

use super::Setup;
use crate::settings::Settings;
use cg_desktop::hotkeys::{Hotkey, Wanted};
use cg_ui::setup::{KeyChoice, Shortcut};
use tokio::sync::watch;

pub struct Shortcuts {
    wanted: watch::Sender<Wanted>,
    /// The new keys that the system has not granted yet.
    trying: Option<(Hotkey, String)>,
}

/// The keys the user has chosen, or the default ones.
pub fn chosen(settings: &Settings) -> Wanted {
    let keys = |key: Hotkey| settings.shortcuts.get(key.id()).cloned().unwrap_or_else(|| key.default_keys().into());
    Hotkey::ALL.map(|key| (key, keys(key))).into()
}

impl Shortcuts {
    pub fn new(wanted: watch::Sender<Wanted>) -> Self {
        Self { wanted, trying: None }
    }

    fn ask(&self, settings: &Settings) {
        let mut wanted = chosen(settings);
        if let Some((key, keys)) = &self.trying {
            wanted.iter_mut().filter(|(other, _)| other == key).for_each(|(_, now)| now.clone_from(keys));
        }
        self.wanted.send_replace(wanted);
    }
}

impl Setup {
    /// While the user presses new keys, the old ones have to reach the settings and do nothing else.
    pub(super) fn record_shortcut(&mut self) {
        self.view.shortcut_problem = None;
        self.shortcuts.trying = None;
        self.shortcuts.wanted.send_replace(Wanted::new());
    }

    pub(super) fn keep_shortcuts(&self) {
        self.shortcuts.ask(&self.parts.settings.get());
    }

    /// Tries other keys for a shortcut, or its default ones.
    pub(super) fn use_shortcut(&mut self, key: Hotkey, keys: Option<String>) {
        let keys = keys.unwrap_or_else(|| key.default_keys().into());
        let has_them = |other: &&Shortcut| other.key != key && other.choice.as_ref().is_some_and(|choice| choice.keys == keys);
        let other = self.view.shortcuts.iter().find(has_them);
        self.view.shortcut_problem = other.map(|other| format!("{} is already the shortcut for {}.", other.keys, other.name));
        self.shortcuts.trying = other.is_none().then_some((key, keys));
        self.keep_shortcuts();
    }

    /// What the system has granted, or which keys the desktop itself has chosen.
    pub(super) fn shortcuts_answered(&mut self, shortcuts: Vec<Shortcut>) {
        let trying = self.shortcuts.trying.as_ref();
        let tried = trying.and_then(|(key, keys)| {
            let has_them = |choice: &KeyChoice| choice.keys == *keys;
            let answer =
                shortcuts.iter().find(|shortcut| shortcut.key == *key && shortcut.choice.as_ref().is_some_and(has_them))?;
            Some((*key, keys.clone(), answer))
        });
        if let Some((key, keys, answer)) = tried {
            self.shortcuts.trying = None;
            if answer.choice.as_ref().is_some_and(|choice| choice.is_granted) {
                self.parts.settings.change(|settings| {
                    if keys == key.default_keys() {
                        settings.shortcuts.remove(key.id());
                    } else {
                        settings.shortcuts.insert(key.id().into(), keys);
                    }
                });
            } else {
                let problem = format!("{} is taken by the desktop or another program. Choose other keys.", answer.keys);
                self.view.shortcut_problem = Some(problem);
                // Back to the ones before. Their answer is what the settings show.
                return self.keep_shortcuts();
            }
        }
        self.view.shortcuts = shortcuts;
    }
}
