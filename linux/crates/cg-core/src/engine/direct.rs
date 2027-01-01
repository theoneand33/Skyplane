//! Instructions that need no model: the name of a saved routine, one keyboard shortcut or the keys to press, a search
//! on the page or on a website, one scroll, the last step to take back, a click on the only control with that label, an
//! application or a website to open, a text to type as it is, a change of what plays, the volume or the window in
//! front, or several of these.
//! They go through the same checks as a model's decision.

use super::join;
use super::scrolling::{LastScroll, plan};
use super::undo;
use crate::controls::Control;
use crate::coordinates::ImageMapping;
use crate::desktop_control::{DesktopControl, MediaControl};
use crate::desktop_request::{DesktopRequest, Openable, Opening, Shortcut, click, opens_first, parse, steps, website};
use crate::key_chord::{KeyChord, Modifier};
use crate::models::{DesktopAction, DesktopActionKind as Kind, ModelDecision, Point2D, ScreenFrame};
use crate::ports::{DesktopExecutor, Installed};
use crate::routines::{Routine, called};
use crate::safety::apps::{AppClass, classify};
use crate::text::{contains_term, fold_words};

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
    if undo::is_asked_for(instruction) {
        return if round == 0 { undo::plan(last_step, frame) } else { None };
    }
    if round == 0 {
        // "Cut and paste" can also be the name of one button.
        let named = || click(instruction).filter(|name| frame.controls.as_ref().is_some_and(|all| all.only(name).is_some()));
        let requests = steps(instruction)?;
        let requests = match named().filter(|_| requests.len() > 1) {
            Some(label) => vec![DesktopRequest::Click { label }],
            None => requests,
        };
        return sequence(requests, frame, desktop, last_scroll).await;
    }
    // Of several steps the model takes over the rest.
    let [request] = <[DesktopRequest; 1]>::try_from(steps(instruction)?).ok()?;
    first(request, round, frame, desktop, last_scroll).await
}

/// All of the steps in one decision. The first has to be possible on the screen `frame`. The others are waited
/// for, and if one does not get possible, or is a scroll, the model takes over from there.
async fn sequence(
    requests: Vec<DesktopRequest>,
    frame: &ScreenFrame,
    desktop: &dyn DesktopExecutor,
    last_scroll: Option<&LastScroll>,
) -> Option<Direct> {
    let mut requests = requests.into_iter();
    let mut direct = first(requests.next()?, 0, frame, desktop, last_scroll).await?;
    let ModelDecision { actions, done, needs_verification, .. } = &mut direct.decision;
    for request in requests {
        let (reason, next, is_all) = match request {
            DesktopRequest::Click { label } => {
                (format!("Click {label}"), DesktopAction { named: Some(label), ..DesktopAction::new(Kind::Click) }, true)
            }
            DesktopRequest::Type { text } => ("Typing".into(), typed(text), true),
            // Where and how far depends on what the steps before bring up, so the model goes on from there.
            DesktopRequest::Scroll(_) => {
                (*done, *needs_verification) = (false, true);
                break;
            }
            other => {
                let mut one = first(other, 0, frame, desktop, last_scroll).await?.decision;
                (one.status_label, one.actions.pop()?, one.done)
            }
        };
        actions.push(DesktopAction { reason, ..next });
        (*done, *needs_verification) = (is_all, !is_all);
    }
    Some(direct)
}

/// One step, or the second half of one in round 1.
async fn first(
    request: DesktopRequest,
    round: usize,
    frame: &ScreenFrame,
    desktop: &dyn DesktopExecutor,
    last_scroll: Option<&LastScroll>,
) -> Option<Direct> {
    let mut target = None;
    let (status_label, action, done) = match (request, round) {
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
            (status, typed(query), true)
        }
        // Where the text would go has to be known.
        (DesktopRequest::Type { text }, 0) if join::keeps_field(frame, frame) => ("Typing".to_owned(), typed(text), true),
        (DesktopRequest::Scroll(scrolling), 0) => {
            let (status, action) = plan(scrolling, frame, last_scroll, desktop.pointer())?;
            (status, action, true)
        }
        // Only alone, since the last step is not known before the others are done.
        (DesktopRequest::UndoStep, _) => return None,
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
        (DesktopRequest::SearchWebsite(results), 0) => {
            let (status, action) = open(Openable::Website(results), desktop).await?;
            (status, action, true)
        }
        (DesktopRequest::Control(control), 0) => {
            let may_mean_microphone =
                matches!(control, DesktopControl::Media(MediaControl::Mute | MediaControl::Unmute)) && is_call(frame);
            if may_mean_microphone || !desktop.can(control).await {
                return None;
            }
            let label = control.label().to_owned();
            let action = DesktopAction { control: Some(control), reason: label.clone(), ..DesktopAction::new(Kind::Control) };
            (label, action, true)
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

/// The same for a step of a routine that only opens or switches to something, with the name of the application that has to
/// be in front once that is done. It fits whatever is on the screen, while any other step is for the model to judge.
pub(super) async fn taught_opening(instruction: &str, desktop: &dyn DesktopExecutor) -> Option<(ModelDecision, String)> {
    let [DesktopRequest::Open(Opening { what, goes_on: false })] = <[DesktopRequest; 1]>::try_from(steps(instruction)?).ok()?
    else {
        return None;
    };
    let (status, action) = open(what, desktop).await?;
    let name = action.app_name.clone()?;
    let front = if name.contains("://") { desktop.browser().await? } else { name };
    // Nothing may rest on it before it is seen there.
    Some((ModelDecision { needs_verification: true, ..decision(status, action, true) }, front))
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

/// Whether people may be talking to each other in the window in front.
fn is_call(frame: &ScreenFrame) -> bool {
    const CALLS: &[&str] = &["meet", "meeting", "call", "huddle", "zoom", "teams", "webex", "jitsi", "reunion", "llamada"];
    let words = fold_words(&format!("{} {}", frame.frontmost_app, frame.window_title));
    classify(&frame.frontmost_app_id, &frame.frontmost_app) == AppClass::Chat || contains_term(&words, CALLS)
}

/// An action at a global screen point, if the picture shows it.
fn at(point: Point2D, kind: Kind, frame: &ScreenFrame) -> Option<DesktopAction> {
    let pixel = ImageMapping::from(frame).from_screen(point)?;
    Some(DesktopAction { x: Some(pixel.x), y: Some(pixel.y), ..DesktopAction::new(kind) })
}

fn typed(text: String) -> DesktopAction {
    DesktopAction { text: Some(text), ..DesktopAction::new(Kind::TypeText) }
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
