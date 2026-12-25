//! Writes down for the user what was done on the desktop, in words they can read.

use super::Shared;
use crate::coordinates::ImageMapping;
use crate::desktop_control::DesktopControl;
use crate::key_chord::{KeyChord, Modifier};
use crate::live_observation::is_private;
use crate::memory::LogKind;
use crate::models::{ActionOutcome, DesktopAction, DesktopActionKind as Kind, ScreenFrame};

impl Shared {
    /// Adds an action to the user's history. `problem` tells why it was not done, or perhaps not.
    pub(super) fn log(&self, action: &DesktopAction, frame: &ScreenFrame, problem: Option<&str>) {
        let Some(text) = describe(action, frame, problem.is_none()) else { return };
        let is_elsewhere = matches!(action.kind, Kind::OpenApp | Kind::FocusApp | Kind::SystemNotify)
            || matches!(action.control, Some(DesktopControl::Media(_)));
        let app = if is_elsewhere { "" } else { &frame.frontmost_app };
        self.remember(self.memory.log(LogKind::Action, &text, app, problem));
    }

    /// Adds that `opening`, which was done before the user had finished speaking, was not wanted.
    pub(super) fn log_way_back(&self, opening: &DesktopAction) {
        let app = opening.app_name.as_deref().unwrap_or_default();
        let text = format!("Went back from {app}, which you did not ask for");
        self.remember(self.memory.log(LogKind::Action, &text, "", None));
    }
}

/// What is wrong with an action that was carried out.
pub(super) fn problem(outcome: &ActionOutcome, frame: &ScreenFrame) -> Option<String> {
    let failed = if outcome.succeeded {
        return None;
    } else if outcome.cancelled {
        return Some("Stopped, so it may not have happened".into());
    } else if outcome.safe_to_replan {
        "Failed"
    } else {
        // After a failed click nobody knows whether it arrived.
        "Failed, but it may have happened"
    };
    // The detail can name a character that was to be typed, or hold what a script printed.
    Some(if is_private(frame) { failed.into() } else { format!("{failed}: {}", outcome.detail) })
}

/// `None` for what changes nothing on the desktop.
fn describe(action: &DesktopAction, frame: &ScreenFrame, is_done: bool) -> Option<String> {
    let tense = |done, planned| if is_done { done } else { planned };
    let to = |verb: &str| match action.reason.trim() {
        "" => verb.to_owned(),
        // The model may name the key of a code that it presses.
        _ if is_private(frame) => verb.to_owned(),
        reason => format!("{verb}: {reason}"),
    };
    let on = |verb: &str| match target(action, frame) {
        // A code can be entered on a keypad on the screen, whose keys can have any name.
        Some(_) if is_private(frame) => format!("{verb} something, not kept because the screen looked private"),
        Some(label) => format!("{verb} “{label}”"),
        None => to(verb),
    };
    let text = action.text.as_deref().unwrap_or_default();
    let app = action.app_name.as_deref().unwrap_or_default();
    Some(match action.kind {
        Kind::Click => on(tense("Clicked", "Click")),
        Kind::DoubleClick => on(tense("Double-clicked", "Double-click")),
        Kind::RightClick => on(tense("Right-clicked", "Right-click")),
        Kind::Drag => to(tense("Dragged", "Drag")),
        Kind::DrawPath => to(tense("Drew", "Draw")),
        Kind::Scroll => to(tense("Scrolled", "Scroll")),
        Kind::ScrollTo if text.is_empty() => to(tense("Scrolled", "Scroll")),
        Kind::ScrollTo => format!("{} “{text}”", tense("Scrolled to", "Scroll to")),
        Kind::TypeText => format!("{} {}", tense("Typed", "Type"), typed(text, frame)),
        Kind::PressKey => format!("{} {}", tense("Pressed", "Press"), pressed(action, frame)),
        Kind::OpenApp => format!("{} {app}", tense("Opened", "Open")),
        Kind::FocusApp => format!("{} {app}", tense("Switched to", "Switch to")),
        Kind::SystemNotify => format!("{} “{text}”", tense("Showed the notification", "Show the notification")),
        Kind::RunScript => to(tense("Ran a script", "Run a script")),
        Kind::Control => {
            format!("{}: {}", tense("Did", "Do"), action.control.map(DesktopControl::label).unwrap_or_default())
        }
        // The steps of a routine are listed themselves.
        Kind::Move | Kind::Wait | Kind::Annotate | Kind::ClearAnnotations | Kind::RunRoutine | Kind::Watch | Kind::Finish => {
            return None;
        }
    })
}

/// The label of what is clicked, if that is certain.
fn target<'f>(action: &DesktopAction, frame: &'f ScreenFrame) -> Option<&'f str> {
    let at = ImageMapping::from(frame).to_screen(action.primary_point()?);
    let label = frame.controls.as_ref()?.at(at)?.label.trim();
    (!label.is_empty()).then_some(label)
}

/// A password, a code or a card number is not kept, and nobody can tell it from other text but by the screen.
fn typed(text: &str, frame: &ScreenFrame) -> String {
    if is_private(frame) {
        let count = text.chars().count();
        let noun = if count == 1 { "character" } else { "characters" };
        return format!("{count} {noun}, not kept because the screen looked private");
    }
    format!("“{text}”")
}

fn pressed(action: &DesktopAction, frame: &ScreenFrame) -> String {
    let key = action.key.as_deref().unwrap_or_default();
    let Some(chord) = KeyChord::parse(key, &action.modifiers) else { return "an unknown key".into() };
    let is_character = chord.key.chars().count() == 1;
    // A code can be typed key by key.
    if is_character && chord.modifiers.iter().all(|held| *held == Modifier::Shift) && is_private(frame) {
        return "a key, not kept because the screen looked private".into();
    }
    chord.modifiers.iter().map(|held| held.name()).chain([chord.key.as_str()]).map(capitalized).collect::<Vec<_>>().join("+")
}

fn capitalized(name: &str) -> String {
    let mut rest = name.chars();
    rest.next().map(|first| first.to_uppercase().chain(rest).collect()).unwrap_or_default()
}
