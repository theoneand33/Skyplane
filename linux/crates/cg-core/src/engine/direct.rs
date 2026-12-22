//! Instructions that need no model: one keyboard shortcut, a search on the page, one scroll, or a
//! click on the only control with that label. They go through the same checks as a model's decision.

use crate::controls::Control;
use crate::coordinates::ImageMapping;
use crate::desktop_request::{DesktopRequest, Shortcut, parse};
use crate::models::{DesktopAction, DesktopActionKind as Kind, ModelDecision, Point2D, ScreenFrame};

pub(super) struct Direct {
    pub decision: ModelDecision,
    /// What it clicks. It has to be in the same place when the click is sent.
    pub target: Option<Control>,
}

/// What to do in this round of the turn. `None` leaves it to the model, also when the first
/// attempt did not work out.
pub(super) fn decide(instruction: &str, round: usize, frame: &ScreenFrame) -> Option<Direct> {
    if round > 1 {
        return None;
    }
    let mut target = None;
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
        (DesktopRequest::Scroll { delta_y }, 0) => {
            // Not where the pointer happens to be, which can be over another window.
            let action = at(frame.controls.as_ref()?.window.center(), Kind::Scroll, frame)?;
            let status = if delta_y < 0.0 { "Scrolling down" } else { "Scrolling up" };
            (status.to_owned(), DesktopAction { delta_y: Some(delta_y), ..action }, true)
        }
        (DesktopRequest::Click { label }, 0) => {
            let control = frame.controls.as_ref()?.only(&label)?;
            // The safety rules read the control's own label here, not what the user called it.
            let reason = format!("Click {}", control.label);
            let action = at(control.place?.center(), Kind::Click, frame)?;
            target = Some(control.clone());
            (reason.clone(), DesktopAction { reason, ..action }, true)
        }
        _ => return None,
    };
    let decision =
        ModelDecision { status_label, actions: vec![action], done, needs_verification: !done, ..ModelDecision::default() };
    Some(Direct { decision, target })
}

/// An action at a global screen point, if the picture shows it.
fn at(point: Point2D, kind: Kind, frame: &ScreenFrame) -> Option<DesktopAction> {
    let pixel = ImageMapping::from(frame).from_screen(point)?;
    Some(DesktopAction { x: Some(pixel.x), y: Some(pixel.y), ..DesktopAction::new(kind) })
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
