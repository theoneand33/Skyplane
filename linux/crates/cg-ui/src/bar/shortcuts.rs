//! The global shortcuts in the settings, and how the user changes their keys.

use super::{Bar, voice};
use crate::look::{quiet, reachable, strong, style, white};
use crate::setup::{KeyChoice, SetupOrder, Shortcut};
use cg_core::hotkey::Hotkey;
use cg_core::key_chord::KeyChord;
use rune::{El, col, row, text};
use rune_kit::headless::ShortcutRecorder;
use rune_kit::{ShortcutRecorderState, ShortcutRejection, shortcut_rejection_message};
use std::collections::HashMap;

/// The keys being pressed for each shortcut.
#[derive(Default)]
pub(super) struct Recorders(HashMap<Hotkey, ShortcutRecorderState>);

impl Recorders {
    fn of(&self, key: Hotkey) -> ShortcutRecorderState {
        self.0.get(&key).cloned().unwrap_or_default()
    }

    fn recording(&self) -> Option<&ShortcutRecorderState> {
        self.0.values().find(|recorder| recorder.is_recording())
    }

    /// Whether the user was pressing keys.
    pub(super) fn stop(&mut self) -> bool {
        let was_recording = self.recording().is_some();
        self.0.clear();
        was_recording
    }
}

/// The keys to talk with, if they work.
fn talk_keys(bar: &Bar) -> Option<&str> {
    let talk = bar.setup.shortcuts.iter().find(|shortcut| shortcut.key == Hotkey::Voice && shortcut.works())?;
    Some(&talk.keys)
}

/// How to talk with the keys. Every desktop that grants shortcuts reports when they go up.
pub(super) fn talk_hint(bar: &Bar) -> Option<El> {
    let keys = talk_keys(bar)?;
    Some(quiet(format!("Hold {keys} while you talk, then let go. Tap it to keep listening."), 12.0).wrap())
}

/// The tooltip of a button that starts listening.
pub(super) fn talk_help(bar: &Bar) -> String {
    talk_keys(bar).map_or_else(|| "Talk".into(), |keys| format!("Talk (or hold {keys})"))
}

pub(super) fn list(bar: &Bar) -> El {
    let shortcuts = &bar.setup.shortcuts;
    if shortcuts.is_empty() {
        return row().child(quiet("No global shortcuts. Use the buttons of the bar.", 12.0));
    }
    let choices: Vec<_> = shortcuts.iter().filter_map(|shortcut| Some((shortcut, shortcut.choice.as_ref()?))).collect();
    if choices.is_empty() {
        let entry =
            |shortcut: &Shortcut| row().gap(7.0).child(quiet(shortcut.name, 12.0)).child(strong(shortcut.keys.clone(), 12.0));
        let entries = row().gap(18.0).children(shortcuts.iter().map(entry));
        return col().w_full().gap(8.0).child(entries).children(talk_hint(bar));
    }
    let entry = |(shortcut, choice): (&Shortcut, &KeyChoice)| {
        row().items_center().gap(8.0).child(quiet(shortcut.name, 12.0)).child(recorder(bar, shortcut, choice))
    };
    // Long keys go to the next line.
    let entries = row().w_full().flex_wrap().gap(16.0).children(choices.into_iter().map(entry));
    col().w_full().gap(8.0).child(entries).children(talk_hint(bar)).children(note(bar))
}

/// What to do now, or what is wrong.
fn note(bar: &Bar) -> Option<El> {
    if let Some(recorder) = bar.fields.recorders.recording() {
        return Some(match recorder.rejection() {
            Some(rejection) => voice::problem(&shortcut_rejection_message(rejection, recorder.refused())),
            None => quiet("Press the new keys. Escape cancels, and Backspace brings back the default.", 12.0).wrap(),
        });
    }
    if let Some(problem) = &bar.setup.shortcut_problem {
        return Some(voice::problem(problem));
    }
    let Shortcut { name, keys, .. } = bar.setup.shortcuts.iter().find(|shortcut| !shortcut.works())?;
    let problem = format!("{keys} for {name} is taken by the desktop or another program. Choose other keys.");
    Some(voice::problem(&problem))
}

/// Shows the keys, and takes others once it is pressed.
fn recorder(bar: &Bar, shortcut: &Shortcut, choice: &KeyChoice) -> El {
    let key = shortcut.key;
    let state = bar.fields.recorders.of(key);
    let is_recording = state.is_recording();
    let label = if is_recording {
        let pressed = state.keycaps().join(if cfg!(target_os = "macos") { "" } else { "+" });
        if pressed.is_empty() { "Press keys…".into() } else { pressed }
    } else {
        shortcut.keys.clone()
    };
    let color = white(if is_recording || shortcut.works() { 1.0 } else { 0.5 });
    let button = reachable(row())
        .h(26.0)
        .px(12.0)
        .radius(13.0)
        .center()
        .fill(white(0.10))
        .hover_fill(white(0.17))
        .border(1.0, white(if is_recording { 0.7 } else { 0.0 }))
        .child(text(label.clone()).font(style(12.0, 500.0)).color(color));
    let begin = {
        let choice = choice.clone();
        move |bar: &mut Bar, _: &mut rune::Tx| {
            let mut state = ShortcutRecorderState::new(choice.keys.parse().ok());
            if !choice.is_granted {
                // The same keys may be free by now.
                state.mark_unregistered();
            }
            state.begin();
            bar.fields.recorders.0.insert(key, state);
            bar.set_up(SetupOrder::RecordShortcut);
        }
    };
    let id = format!("shortcut-{}", key.id());
    ShortcutRecorder::new(id, &state, button, move |bar: &mut Bar| bar.fields.recorders.0.entry(key).or_default())
        .label(format!("Keys for {}: {label}", shortcut.name))
        .on_begin(begin)
        .on_cancel(|bar, _| bar.set_up(SetupOrder::KeepShortcuts))
        .on_validate(move |bar, pressed, _| {
            let keys = pressed.map(ToString::to_string);
            if keys.as_ref().is_some_and(|keys| KeyChord::parse(keys, &[]).is_none()) {
                return Err(ShortcutRejection::Message("That key can't be part of a shortcut.".into()));
            }
            bar.set_up(SetupOrder::UseShortcut { key, keys });
            Ok(())
        })
        .build()
}
