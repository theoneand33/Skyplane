//! Instructions that need no model: the name of a saved routine, one keyboard shortcut or the keys to press, a search
//! on the page, one scroll, the last step to take back, a click on the only control with that label, or an application
//! or a website to open.
//! They go through the same checks as a model's decision.

use super::scrolling::{LastScroll, plan};
use super::undo;
use crate::controls::Control;
use crate::coordinates::ImageMapping;
use crate::desktop_request::{DesktopRequest, Openable, Opening, Shortcut, opens_first, parse, website};
use crate::key_chord::{KeyChord, Modifier};
use crate::models::{DesktopAction, DesktopActionKind as Kind, ModelDecision, Point2D, ScreenFrame};
use crate::ports::{DesktopExecutor, Installed};
use crate::routines::{Routine, called};
use crate::safety::apps::{AppClass, classify};

pub(super) struct Direct {
    pub decision: ModelDecision,
    /// What it clicks. It has to be in the same place when the click is sent.
    pub target: Option<Control>,
}

/// What to do in this round of the turn. `None` leaves it to the model, also when the first
/// attempt did not work out.
pub(super) async fn decide(
    instruction: &str,
    round: usize,
    frame: &ScreenFrame,
    desktop: &dyn DesktopExecutor,
    routines: &[Routine],
    last_scroll: Option<&LastScroll>,
    last_step: Option<&undo::Done>,
) -> Option<Direct> {
    if round > 1 {
        return None;
    }
    if let Some(Routine { name, .. }) = called(instruction, routines) {
        let action =
            DesktopAction { text: Some(name.clone()), reason: format!("Run {name}"), ..DesktopAction::new(Kind::RunRoutine) };
        return (round == 0).then(|| Direct { decision: decision(format!("Running {name}"), action, true), target: None });
    }
    let mut target = None;
    let (status_label, action, done) = match (parse(instruction)?, round) {
        (DesktopRequest::Shortcut(shortcut), 0) => {
            let (status, modifiers, key) = keys(shortcut);
            (status.to_owned(), press(modifiers, key), true)
        }
        (DesktopRequest::Press(KeyChord { key, modifiers }), 0) => {
            let held: Vec<_> = modifiers.into_iter().map(Modifier::name).collect();
            let status = format!("Pressing {}", [&held[..], &[key.as_str()]].concat().join("+"));
            (status, press(&held, &key), true)
        }
        (DesktopRequest::FindInPage { query }, 0) => (format!("Finding “{query}”"), press(&[MAIN], "f"), false),
        (DesktopRequest::FindInPage { query }, 1) => {
            let status = format!("Finding “{query}”");
            (status, DesktopAction { text: Some(query), ..DesktopAction::new(Kind::TypeText) }, true)
        }
        (DesktopRequest::Scroll(scrolling), 0) => {
            let (status, action) = plan(scrolling, frame, last_scroll, desktop.pointer())?;
            (status, action, true)
        }
        (DesktopRequest::UndoStep, 0) => return undo::plan(last_step, frame),
        (DesktopRequest::Click { label }, 0) => {
            let control = frame.controls.as_ref()?.only(&label)?;
            // The safety rules read the control's own label here, not what the user called it.
            let reason = format!("Click {}", control.label);
            let action = at(control.place?.center(), Kind::Click, frame)?;
            target = Some(control.clone());
            (reason.clone(), DesktopAction { reason, ..action }, true)
        }
        (DesktopRequest::Open(opening), 0) => {
            let (status, action) = open(opening.what, desktop).await?;
            (status, action, !opening.goes_on)
        }
        _ => return None,
    };
    Some(Direct { decision: decision(status_label, action, done), target })
}

/// What `instruction` asks to open, alone or as its first step. Of an instruction that breaks off after that
/// this is the clear part.
pub(super) async fn opening(instruction: &str, desktop: &dyn DesktopExecutor) -> Option<ModelDecision> {
    let opening = match parse(instruction) {
        Some(DesktopRequest::Open(opening)) => opening,
        _ => Opening { what: opens_first(instruction)?, goes_on: true },
    };
    let (status, action) = open(opening.what, desktop).await?;
    Some(decision(status, action, !opening.goes_on))
}

pub(super) fn decision(status_label: String, action: DesktopAction, done: bool) -> ModelDecision {
    ModelDecision { status_label, actions: vec![action], done, needs_verification: !done, ..ModelDecision::default() }
}

/// Opens what has this name, if it is certain what that is.
pub(super) async fn open(what: Openable, desktop: &dyn DesktopExecutor) -> Option<(String, DesktopAction)> {
    let action = |kind, name: &str| DesktopAction { app_name: Some(name.to_owned()), ..DesktopAction::new(kind) };
    // An application is opened by its own name, which the safety rules read, and not by what the user called it.
    let site = match what {
        Openable::App(said) => match desktop.installed(&said).await {
            Installed::One(name) => return Some((format!("Switching to {name}"), action(Kind::FocusApp, &name))),
            Installed::Unclear | Installed::None => return None,
        },
        Openable::Named(said) => match desktop.installed(&said).await {
            Installed::One(name) => return Some((format!("Opening {name}"), action(Kind::OpenApp, &name))),
            Installed::Unclear => return None,
            Installed::None => website(&said)?,
        },
        Openable::Website(site) => site,
    };
    // The safety rules take an address with a word such as "password" for a password manager, which would end
    // the turn. The model can find another way to the page.
    if classify(&site.url, &site.url) == AppClass::Credentials {
        return None;
    }
    Some((format!("Opening {}", site.name), action(Kind::OpenApp, &site.url)))
}

/// An action at a global screen point, if the picture shows it.
fn at(point: Point2D, kind: Kind, frame: &ScreenFrame) -> Option<DesktopAction> {
    let pixel = ImageMapping::from(frame).from_screen(point)?;
    Some(DesktopAction { x: Some(pixel.x), y: Some(pixel.y), ..DesktopAction::new(kind) })
}

pub(super) fn press(modifiers: &[&str], key: &str) -> DesktopAction {
    let modifiers = modifiers.iter().map(|&name| name.to_owned()).collect();
    DesktopAction { key: Some(key.into()), modifiers, ..DesktopAction::new(Kind::PressKey) }
}

const MAIN: &str = Modifier::MAIN_NAME;

/// What to say meanwhile, and the keys that the applications of this system agree on.
pub(super) fn keys(shortcut: Shortcut) -> (&'static str, &'static [&'static str], &'static str) {
    let is_mac = cfg!(target_os = "macos");
    match shortcut {
        Shortcut::Copy => ("Copying selection", &[MAIN], "c"),
        Shortcut::SelectAll => ("Selecting all", &[MAIN], "a"),
        Shortcut::NextTab => ("Switching tabs", &["ctrl"], "tab"),
        Shortcut::PreviousTab => ("Switching tabs", &["ctrl", "shift"], "tab"),
        Shortcut::NewTab => ("Opening new tab", &[MAIN], "t"),
        Shortcut::CloseTab => ("Closing tab", &[MAIN], "w"),
        Shortcut::Reload => ("Reloading page", &[MAIN], "r"),
        Shortcut::AddressBar => ("Focusing address bar", &[MAIN], "l"),
        Shortcut::GoBack if is_mac => ("Going back", &[MAIN], "["),
        Shortcut::GoBack => ("Going back", &["alt"], "left"),
        Shortcut::GoForward if is_mac => ("Going forward", &[MAIN], "]"),
        Shortcut::GoForward => ("Going forward", &["alt"], "right"),
        Shortcut::Save => ("Saving", &[MAIN], "s"),
        Shortcut::ZoomIn => ("Zooming in", &[MAIN], "plus"),
        Shortcut::ZoomOut => ("Zooming out", &[MAIN], "minus"),
        Shortcut::Tab => ("Moving focus", &[], "tab"),
        Shortcut::ShiftTab => ("Moving focus", &["shift"], "tab"),
        Shortcut::Escape => ("Pressing Escape", &[], "escape"),
        Shortcut::Undo => ("Undoing", &[MAIN], "z"),
        Shortcut::Redo if cfg!(windows) => ("Redoing", &[MAIN], "y"),
        Shortcut::Redo => ("Redoing", &[MAIN, "shift"], "z"),
        Shortcut::Find => ("Opening Find", &[MAIN], "f"),
    }
}
