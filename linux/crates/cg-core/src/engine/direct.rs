//! Instructions that are one keyboard shortcut or a search on the page. They need no model, but
//! they go through the same checks as a model's decision.

use crate::desktop_request::{DesktopRequest, Shortcut, parse};
use crate::models::{DesktopAction, DesktopActionKind as Kind, ModelDecision};

/// What to do in this round of the turn. `None` leaves it to the model, also when the first
/// attempt did not work out.
pub(super) fn decide(instruction: &str, round: usize) -> Option<ModelDecision> {
    if round > 1 {
        return None;
    }
    let (status_label, action, done) = match (parse(instruction)?, round) {
        (DesktopRequest::Shortcut(shortcut), 0) => {
            let (status, modifiers, key) = keys(shortcut);
            (status.to_owned(), press(modifiers, key), true)
        }
        (DesktopRequest::FindInPage { query }, 0) => (format!("Finding “{query}”"), press(&["ctrl"], "f"), false),
        (DesktopRequest::FindInPage { query }, 1) => {
            let status = format!("Finding “{query}”");
            (status, DesktopAction { text: Some(query), ..DesktopAction::new(Kind::TypeText) }, true)
        }
        _ => return None,
    };
    Some(ModelDecision { status_label, actions: vec![action], done, needs_verification: !done, ..ModelDecision::default() })
}

fn press(modifiers: &[&str], key: &str) -> DesktopAction {
    let modifiers = modifiers.iter().map(|&name| name.to_owned()).collect();
    DesktopAction { key: Some(key.into()), modifiers, ..DesktopAction::new(Kind::PressKey) }
}

/// What to say meanwhile, and the keys that Linux applications agree on.
fn keys(shortcut: Shortcut) -> (&'static str, &'static [&'static str], &'static str) {
    match shortcut {
        Shortcut::Copy => ("Copying selection", &["ctrl"], "c"),
        Shortcut::SelectAll => ("Selecting all", &["ctrl"], "a"),
        Shortcut::NextTab => ("Switching tabs", &["ctrl"], "tab"),
        Shortcut::PreviousTab => ("Switching tabs", &["ctrl", "shift"], "tab"),
        Shortcut::NewTab => ("Opening new tab", &["ctrl"], "t"),
        Shortcut::CloseTab => ("Closing tab", &["ctrl"], "w"),
        Shortcut::Reload => ("Reloading page", &["ctrl"], "r"),
        Shortcut::AddressBar => ("Focusing address bar", &["ctrl"], "l"),
        Shortcut::GoBack => ("Going back", &["alt"], "left"),
        Shortcut::GoForward => ("Going forward", &["alt"], "right"),
        Shortcut::Save => ("Saving", &["ctrl"], "s"),
        Shortcut::ZoomIn => ("Zooming in", &["ctrl"], "plus"),
        Shortcut::ZoomOut => ("Zooming out", &["ctrl"], "minus"),
        Shortcut::Tab => ("Moving focus", &[], "tab"),
        Shortcut::ShiftTab => ("Moving focus", &["shift"], "tab"),
        Shortcut::Escape => ("Pressing Escape", &[], "escape"),
        Shortcut::Undo => ("Undoing", &["ctrl"], "z"),
        Shortcut::Redo => ("Redoing", &["ctrl", "shift"], "z"),
        Shortcut::Find => ("Opening Find", &["ctrl"], "f"),
    }
}
