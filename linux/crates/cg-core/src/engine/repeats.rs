//! Notices when the model asks again for something this turn already did, so that no form is
//! submitted twice and a stuck model does not scroll forever.

use super::fence::is_unchanged;
use super::join::{chord, selects_all, undoes};
use super::scrolling::measured;
use crate::file_drop;
use crate::models::{DesktopAction, DesktopActionKind as Kind, ScreenFrame};
use crate::movement::Movement;
use crate::text::fold_words;
use std::collections::HashSet;
use std::path::Path;

/// How often the same harmless action may run in a row while the screen keeps changing. A scroll that is seen to move
/// the view may go on.
const MAX_IN_A_ROW: usize = 3;

/// What makes two actions the same: where they act and what they do, not how they are explained.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct Fingerprint {
    kind: Kind,
    app: String,
    detail: String,
}

impl Fingerprint {
    pub(super) fn new(action: &DesktopAction, frame: &ScreenFrame, home: &Path) -> Self {
        let app = app_key(frame);
        // Rounded to whole pixels; precision also applies to the numbers inside points and lists.
        let (kind, app, detail) = match action.kind {
            Kind::OpenApp | Kind::FocusApp => (Kind::OpenApp, String::new(), app_name(action)),
            Kind::Click | Kind::DoubleClick | Kind::RightClick | Kind::Move => {
                (action.kind, app, format!("{:.0?} {:?}", action.start(), held(action)))
            }
            Kind::Drag | Kind::DrawPath => {
                let files = file_drop::canonical_paths(&action.file_paths, home);
                (action.kind, app, format!("{:.0?} {:.0?} {files:?}", action.end(), action.resolved_strokes()))
            }
            Kind::Scroll => (action.kind, app, format!("{:.0?} {:.0?} {:.0?}", action.start(), action.delta_x, action.delta_y)),
            Kind::ScrollTo => {
                let what = action.text.as_deref().map(normal);
                (action.kind, app, format!("{:.0?} {:.0?} {:.0?} {what:?}", action.start(), action.delta_x, action.delta_y))
            }
            Kind::TypeText | Kind::RunScript => (action.kind, app, action.text.clone().unwrap_or_default()),
            Kind::PressKey => {
                // A key has several names. One that is unknown is not pressed.
                let key = chord(action).map_or_else(|| action.key.clone().unwrap_or_default(), |chord| chord.key);
                (action.kind, app, format!("{:?} {key}", held(action)))
            }
            Kind::Wait => (action.kind, app, format!("{:?}", action.duration_ms)),
            Kind::Annotate => {
                let drawing = action
                    .annotation
                    .as_ref()
                    .map(|a| format!("{:?} {:?} {:.0?}", a.kind, a.label, (a.rect, a.point, a.to_point, &a.points, &a.strokes)));
                (action.kind, app, drawing.unwrap_or_default())
            }
            Kind::SystemNotify => {
                let text = action.text.as_ref().unwrap_or(&action.reason);
                (action.kind, String::new(), format!("{:?} {text}", action.app_name))
            }
            Kind::RunRoutine | Kind::Watch => {
                (action.kind, String::new(), fold_words(action.text.as_deref().unwrap_or_default()))
            }
            Kind::Control => (action.kind, app, format!("{:?}", action.control)),
            Kind::ClearAnnotations | Kind::Finish => (action.kind, String::new(), String::new()),
        };
        Self { kind, app, detail }
    }

    /// Whether it is this key alone.
    fn is_return(&self) -> bool {
        self.kind == Kind::PressKey && self.detail == "[] return"
    }
}

/// The modifiers in one order and spelling.
fn held(action: &DesktopAction) -> Vec<String> {
    let mut modifiers: Vec<_> = action.modifiers.iter().map(|name| normal(name)).filter(|name| !name.is_empty()).collect();
    modifiers.sort();
    modifiers
}

#[derive(Default, Clone)]
pub(super) struct Repeats {
    /// Actions that change something; each runs once per turn, and Return once for each text.
    done: HashSet<Fingerprint>,
    opened_apps: HashSet<String>,
    /// The application opened last, and the one in front before that.
    last_opened: Option<(String, String)>,
    /// The last action that may be repeated, the screen it ran on, and how often it ran in a row.
    last_repeatable: Option<(Fingerprint, ScreenFrame, usize)>,
}

impl Repeats {
    /// Why `action` must not run again, if it must not.
    pub(super) fn objection(
        &self,
        action: &DesktopAction,
        seen: &Fingerprint,
        frame: &ScreenFrame,
        max_hash_delta: u32,
    ) -> Option<String> {
        match action.kind {
            Kind::Wait => None,
            Kind::OpenApp | Kind::FocusApp => {
                let name = &seen.detail;
                let in_front = is_in_front(frame, name);
                let again = (self.opened_apps.contains(name) && in_front)
                    || self
                        .last_opened
                        .as_ref()
                        .is_some_and(|(last, before)| last == name && (in_front || *before == app_key(frame)));
                (again && !name.is_empty())
                    .then(|| format!("Skipped already-completed app switch: {}", action.app_name.as_deref().unwrap_or_default()))
            }
            kind if is_repeatable(action) => {
                let (_, screen, count) = self.last_repeatable.as_ref().filter(|(last, ..)| last == seen)?;
                let movement = if kind == Kind::Scroll { measured(action, screen, frame) } else { Movement::Unsure };
                // A page may be as long as it likes, as long as it moves.
                if matches!(movement, Movement::Moved(_)) {
                    return None;
                }
                if movement == Movement::Still || is_unchanged(frame, screen, max_hash_delta) {
                    Some(format!("Skipped repeated {} on unchanged screen", kind.as_str()))
                } else {
                    (*count >= MAX_IN_A_ROW).then(|| format!("Skipped repeated {} after reaching repeat bound", kind.as_str()))
                }
            }
            kind => self.done.contains(seen).then(|| format!("Skipped already-completed action: {}", kind.as_str())),
        }
    }

    /// Whether this beginning of a text could become one that was typed already.
    pub(super) fn may_be_typed_again(&self, beginning: &str, frame: &ScreenFrame) -> bool {
        let app = app_key(frame);
        self.done.iter().any(|done| done.kind == Kind::TypeText && done.app == app && done.detail.starts_with(beginning))
    }

    pub(super) fn record(&mut self, action: &DesktopAction, seen: Fingerprint, frame: &ScreenFrame) {
        match action.kind {
            // Waiting between two scrolls does not make the second one new.
            Kind::Wait => {}
            Kind::OpenApp | Kind::FocusApp => {
                self.last_repeatable = None;
                if !seen.detail.is_empty() {
                    self.opened_apps.insert(seen.detail.clone());
                    self.last_opened = Some((seen.detail, app_key(frame)));
                }
            }
            _ if is_repeatable(action) => {
                let before = self.last_repeatable.take().filter(|(last, ..)| *last == seen).map_or(0, |(.., count)| count);
                self.last_repeatable = Some((seen, frame.clone(), before + 1));
            }
            _ => {
                self.last_repeatable = None;
                if action.text.as_deref().is_some_and(|text| action.kind == Kind::TypeText && !text.trim().is_empty()) {
                    // Return is for the text before it. This one is new, or it would not have been typed.
                    self.done.retain(|done| !(done.is_return() && done.app == seen.app));
                }
                self.done.insert(seen);
            }
        }
    }
}

/// Actions that make sense several times in a row, such as scrolling down a long page.
fn is_repeatable(action: &DesktopAction) -> bool {
    const NAVIGATION_KEYS: &[&str] = &[
        "up",
        "down",
        "left",
        "right",
        "uparrow",
        "downarrow",
        "leftarrow",
        "rightarrow",
        "tab",
        "pageup",
        "pagedown",
        "home",
        "end",
    ];
    match action.kind {
        Kind::Scroll | Kind::ScrollTo | Kind::Move | Kind::Annotate | Kind::ClearAnnotations | Kind::SystemNotify => true,
        // A game can take longer than one run may.
        Kind::RunScript => true,
        // Each field that gets another text needs it.
        Kind::PressKey if selects_all(action) => true,
        // Some applications undo a text word by word.
        Kind::PressKey if undoes(action) => true,
        Kind::PressKey => {
            action.modifiers.iter().all(|m| m.trim().is_empty())
                && NAVIGATION_KEYS.contains(&normal(action.key.as_deref().unwrap_or_default()).as_str())
        }
        _ => false,
    }
}

fn normal(text: &str) -> String {
    text.trim().to_lowercase()
}

fn app_name(action: &DesktopAction) -> String {
    normal(action.app_name.as_deref().unwrap_or_default())
}

fn app_key(frame: &ScreenFrame) -> String {
    let id = normal(&frame.frontmost_app_id);
    if id.is_empty() { normal(&frame.frontmost_app) } else { id }
}

fn is_in_front(frame: &ScreenFrame, name: &str) -> bool {
    let (front, id) = (normal(&frame.frontmost_app), normal(&frame.frontmost_app_id));
    (!front.is_empty() && (front.contains(name) || name.contains(&front))) || id.rsplit('.').next() == Some(name)
}
