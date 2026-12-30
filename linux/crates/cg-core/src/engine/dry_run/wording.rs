//! Recorded actions in words, for the log. A text is never quoted, and of an address only the website is named.

use crate::key_chord::{KeyChord, Modifier};
use crate::models::DesktopActionKind as Kind;
use crate::routines::{Does, Recorded, Why};

pub(super) fn told(recorded: &Recorded) -> String {
    let does = verb(recorded.kind);
    match &recorded.does {
        Does::Control { role, label, held, .. } => {
            let held = if held.is_empty() { String::new() } else { format!(" with {} held", held.join("+")) };
            format!("{does} the {role} “{label}”{held}")
        }
        Does::Keys(keys) => match KeyChord::parse(keys, &[]) {
            // A text can be written key by key.
            Some(chord) if chord.key.chars().count() == 1 && chord.modifiers.iter().all(|held| *held == Modifier::Shift) => {
                "press a character key".into()
            }
            _ => format!("press {keys}"),
        },
        Does::Text(_) => does.into(),
        Does::Open(name) => format!("open {}", website(name)),
        Does::Desktop(control) => control.label().to_lowercase(),
        Does::Routine(name) => format!("run the routine “{name}”"),
        Does::NotRepeatable(why) => format!("{does} ({})", reason(*why)),
    }
}

fn verb(kind: Kind) -> &'static str {
    match kind {
        Kind::Click => "click",
        Kind::DoubleClick => "double-click",
        Kind::RightClick => "right-click",
        Kind::Move => "point at",
        Kind::Drag => "drag",
        Kind::DrawPath => "draw",
        Kind::Scroll | Kind::ScrollTo => "scroll",
        Kind::TypeText => "type a text",
        Kind::PressKey => "press a key",
        Kind::OpenApp | Kind::FocusApp => "open something",
        Kind::Wait => "wait",
        Kind::Annotate | Kind::ClearAnnotations => "draw on the screen",
        Kind::SystemNotify => "show a notification",
        Kind::RunScript => "run a script",
        Kind::RunRoutine => "run a routine",
        Kind::Watch => "watch for something",
        Kind::Control => "change the sound or a window",
        Kind::Finish => "finish",
    }
}

fn reason(why: Why) -> &'static str {
    match why {
        Why::NoFixedWay => "different each time",
        Why::NothingNamed => "nothing with a name was there",
        Why::SeveralAlike => "one of several with the same name",
        Why::SwitchUnclear => "a switch whose state was not clear",
        Why::NotSaid => "not named in the step",
        Why::Private => "private",
        Why::UnknownKey => "unknown key",
        Why::UnknownApp => "unknown app",
        Why::CutOff => "stopped or failed on the way",
    }
}

/// The rest of an address can hold what the user looked for.
fn website(name: &str) -> &str {
    let address = name.split_once("://").map_or(name, |(_, rest)| rest);
    let host = address.split(['/', '\\', '?', '#']).next().unwrap_or_default();
    // A name and a password can stand before it.
    host.rsplit('@').next().unwrap_or_default()
}
