//! Takes back the last step when the user says "undo that".
//!
//! The application's own undo is right only after a change to a text, and only where that change was made: after a
//! scroll or a switch it would take back something of the user's. So the steps are kept with the screen that each was
//! done on, and the opposite of the last one follows from them. Where that is not certain the model is told what the step
//! was, and finds the way back or says that there is none.

use super::direct::{Direct, decision, keys, press};
use super::fence::{is_unchanged, same_geometry};
use super::progress::shorten;
use super::{Shared, join, proof};
use crate::desktop_request::{DesktopRequest, Shortcut, parse};
use crate::key_chord::Modifier;
use crate::models::{DesktopAction, DesktopActionKind as Kind, ModelDecision, ScreenFrame};
use crate::movement::Movement;
use crate::safety::apps::{AppClass, classify};
use crate::text::whole_value;
use std::collections::VecDeque;
use std::sync::Arc;

/// How far "undo that" goes back if it is said again and again.
const MAX_STEPS: usize = 20;
const NOTHING_LEFT: &str = "There is no step of mine left to undo. Say “undo” for the last change in this window.";

/// Shortcuts that take each other back. Tab is none: in a text it writes something.
const OPPOSITES: &[(Shortcut, Shortcut)] = &[
    (Shortcut::NextTab, Shortcut::PreviousTab),
    (Shortcut::GoBack, Shortcut::GoForward),
    (Shortcut::ZoomIn, Shortcut::ZoomOut),
    (Shortcut::Undo, Shortcut::Redo),
];

/// Whether the user asks to take back the last step, and nothing else.
pub(super) fn is_asked_for(instruction: &str) -> bool {
    parse(instruction) == Some(DesktopRequest::UndoStep)
}

/// Something that Skyplane did.
#[derive(Debug, Clone)]
pub(super) struct Done {
    action: DesktopAction,
    /// The screen it was done on, without the picture.
    on: ScreenFrame,
    /// Whether all of it is known to have happened.
    is_whole: bool,
    /// Whether taking it back has begun, so that a part of it may be undone.
    is_tried: bool,
    /// Whether the user did something after it, or may have while the screen was not shared.
    is_followed: bool,
}

/// The last steps, oldest first. They are gone when Skyplane is closed.
#[derive(Default)]
pub(super) struct Steps(VecDeque<Done>);

impl Steps {
    pub fn last(&self) -> Option<&Done> {
        self.0.back()
    }

    /// `action` is about to happen.
    pub fn begin(&mut self, action: &DesktopAction, on: &ScreenFrame) {
        // Those of a routine are steps of their own.
        const NO_STEPS: &[Kind] =
            &[Kind::Move, Kind::Wait, Kind::Annotate, Kind::ClearAnnotations, Kind::SystemNotify, Kind::RunRoutine, Kind::Finish];
        if NO_STEPS.contains(&action.kind) {
            return;
        }
        // The whole text takes the place of its beginning, which was typed while the model was still writing.
        self.0.pop_back_if(|last| !last.is_whole && is_beginning(&last.action, action));
        if self.0.len() == MAX_STEPS {
            self.0.pop_front();
        }
        let on = ScreenFrame { jpeg: Arc::from([]), shades: None, ..on.clone() };
        self.0.push_back(Done { action: action.clone(), on, is_whole: false, is_tried: false, is_followed: false });
    }

    /// What began under `id` worked. It is `action`, of which only a part may have been known then.
    pub fn end(&mut self, id: &str, action: &DesktopAction) {
        if let Some(done) = self.0.iter_mut().rfind(|done| done.action.id == id) {
            (done.action, done.is_whole) = (action.clone(), true);
        }
    }

    /// `action` did not happen after all. If it is only the rest of a text, the beginning of that was typed before, so
    /// the step stays.
    pub fn drop(&mut self, action: &DesktopAction) {
        self.0.retain(|done| done.action != *action);
    }

    /// The way back from a scroll is no longer than the way that the view went.
    pub fn scrolled(&mut self, id: &str, movement: Movement) {
        match movement {
            Movement::Still => self.0.retain(|done| done.action.id != id),
            Movement::Unsure => {}
            Movement::Moved(by) => {
                let Some(done) = self.0.iter_mut().rfind(|done| done.action.id == id) else { return };
                let DesktopAction { delta_x, delta_y, .. } = &mut done.action;
                let asked = delta_x.unwrap_or(0.0).abs().max(delta_y.unwrap_or(0.0).abs());
                if by < asked {
                    for delta in [delta_x, delta_y].into_iter().flatten() {
                        *delta *= by / asked;
                    }
                }
            }
        }
    }

    /// The user did something of their own, or may have.
    pub fn user_acted(&mut self) {
        self.0.iter_mut().for_each(|done| done.is_followed = true);
    }

    pub fn try_last(&mut self) {
        if let Some(last) = self.0.back_mut() {
            last.is_tried = true;
        }
    }

    /// The last step is undone.
    pub fn take_back(&mut self) {
        self.0.pop_back();
    }
}

fn is_beginning(part: &DesktopAction, whole: &DesktopAction) -> bool {
    let (Some(part_text), Some(text)) = (&part.text, &whole.text) else { return false };
    (part.kind, whole.kind) == (Kind::TypeText, Kind::TypeText) && text.starts_with(part_text.as_str())
}

/// How to take back `last` without the model. `None` if it is not certain.
pub(super) fn plan(last: Option<&Done>, now: &ScreenFrame) -> Option<Direct> {
    let Some(Done { action, on, is_whole, is_tried, is_followed }) = last else {
        let reply = ModelDecision { spoken_reply: NOTHING_LEFT.into(), ..ModelDecision::default() };
        return Some(Direct { decision: reply, target: None });
    };
    if !is_whole || *is_tried || *is_followed {
        return None;
    }
    let is_there = join::other_window(on, now).is_none();
    let place = |frame: &ScreenFrame| frame.controls.as_ref().map(|controls| controls.window);
    let is_in_place = is_there && same_geometry(on, now) && place(on) == place(now);
    let mut target = None;
    let (status, back) = match action.kind {
        // A line break can send something. A key such as Backspace may have changed nothing, and then the undo of the
        // application would take back something else.
        Kind::TypeText if is_there && join::stays_in_field(action) && join::keeps_field(on, now) && holds_only(action, now) => {
            let (status, modifiers, key) = keys(Shortcut::Undo);
            (status.to_owned(), press(modifiers, key))
        }
        // If nothing changed, such as with only one tab, the opposite would be a step of its own.
        Kind::PressKey if is_there && !is_unchanged(on, now, 0) => {
            let (status, modifiers, key) = keys(opposite(action)?);
            (status.to_owned(), press(modifiers, key))
        }
        Kind::Scroll if is_in_place => {
            let turned = |delta: Option<f64>| delta.map(|delta| -delta);
            let (delta_x, delta_y) = (turned(action.delta_x), turned(action.delta_y));
            // Without a distance the desktop chooses one.
            delta_x.or(delta_y)?;
            ("Scrolling back".into(), DesktopAction { delta_x, delta_y, ..again(action) })
        }
        Kind::Click if is_in_place => {
            let (was, is) = (join::control_at(on, action)?, join::control_at(now, action)?);
            let is_switched = was.is_same(is) && was.is_on.is_some() && is.is_on.is_some() && was.is_on != is.is_on;
            is_switched.then_some(())?;
            target = Some(is.clone());
            ("Switching back".into(), DesktopAction { reason: format!("Click {} again", is.label), ..again(action) })
        }
        Kind::OpenApp | Kind::FocusApp
            if ![&on.frontmost_app_id, &now.frontmost_app_id].iter().any(|id| id.is_empty())
                && on.frontmost_app_id != now.frontmost_app_id
                && !on.frontmost_app.is_empty()
                && classify(&on.frontmost_app_id, &on.frontmost_app) != AppClass::Credentials =>
        {
            let name = &on.frontmost_app;
            let back = DesktopAction { app_name: Some(name.clone()), ..DesktopAction::new(Kind::FocusApp) };
            (format!("Going back to {name}"), back)
        }
        _ => return None,
    };
    // Whether the application undid a change, and all of it, has to be seen.
    let needs_verification = matches!(action.kind, Kind::TypeText | Kind::Click);
    Some(Direct { decision: ModelDecision { needs_verification, ..decision(status, back, true) }, target })
}

/// The same kind of action at the same place.
fn again(action: &DesktopAction) -> DesktopAction {
    let DesktopAction { kind, x, y, modifiers, .. } = action.clone();
    DesktopAction { x, y, modifiers, ..DesktopAction::new(kind) }
}

/// Whether a field shows exactly the text of `typing`. If the user has typed on, which not every desktop tells, that
/// would be undone first.
fn holds_only(typing: &DesktopAction, now: &ScreenFrame) -> bool {
    typing.text.as_deref().and_then(whole_value).is_some_and(|shown| now.ax_summary.contains(&shown))
}

fn opposite(action: &DesktopAction) -> Option<Shortcut> {
    let pressed = join::chord(action)?;
    let is_pressed = |shortcut: Shortcut| {
        let (_, modifiers, key) = keys(shortcut);
        join::chord(&press(modifiers, key)).as_ref() == Some(&pressed)
    };
    let both_ways = OPPOSITES.iter().flat_map(|&(one, other)| [(one, other), (other, one)]);
    both_ways.into_iter().find(|(done, _)| is_pressed(*done)).map(|(_, back)| back)
}

impl Shared {
    /// What the model is told when the user asks to take back the last step.
    pub(super) fn undo_note(&self, instruction: &str) -> Option<String> {
        if !is_asked_for(instruction) {
            return None;
        }
        self.state().steps.last().map(render)
    }

    /// Whether the screen shows that `steps` took back all of the text that was typed last: the application tells the
    /// same as before it. Some undo a text word by word, or bring back what it replaced only after that.
    pub(super) fn shows_undone(&self, steps: &[proof::Step], now: &ScreenFrame) -> bool {
        let (Some(first), Some(last)) = (steps.first(), self.state().steps.last().cloned()) else { return false };
        let text = last.action.text.filter(|_| last.action.kind == Kind::TypeText);
        let Some(shown) = text.as_deref().and_then(whole_value) else { return false };
        let count = |frame: &ScreenFrame| frame.ax_summary.matches(&shown).count();
        let is_as_before = now.ax_summary == last.on.ax_summary;
        join::keeps_field(&first.on, now) && count(now) < count(&first.on) && is_as_before
    }
}

fn render(last: &Done) -> String {
    let Done { action, on, is_whole, is_tried, is_followed } = last;
    let detail = |name: &str, value: Option<&str>| value.map(|value| format!(", {name}: {}", shorten(value))).unwrap_or_default();
    let keys = action.key.as_ref().map(|key| [&action.modifiers[..], std::slice::from_ref(key)].concat().join("+"));
    let what = [
        action.kind.as_str().to_owned(),
        detail("reason", Some(action.reason.as_str()).filter(|reason| !reason.is_empty())),
        detail("text", action.text.as_deref()),
        detail("keys", keys.as_deref()),
        detail("opened", action.app_name.as_deref()),
        detail("application in front before it", Some(&on.frontmost_app)),
    ]
    .concat();
    let whole = if *is_whole { "" } else { " It was cut off or failed, so it may have happened only in part, or not at all." };
    let tried = if *is_tried { " Undoing it has begun, so look first at how much of it is still there." } else { "" };
    let followed = if *is_followed { " The user may have done something since, which has to stay." } else { "" };
    format!(
        "[Undo]\nThe user wants you to take back the last step that Skyplane did, and nothing else. It was: {what}.{whole}{tried}{followed}\n\
         Use what the application has for it: its undo ({}+Z) after a change to its content, the opposite action, an Undo button, \
         or closing what the step opened. What the user or an earlier step did has to stay. Once the screen shows that the step is \
         undone, return actions: [], done: true, needsVerification: false. If it cannot be undone, such as a message that was \
         sent, do nothing in its place: return actions: [], done: false, needsVerification: false, and say so briefly in \
         spokenReply.",
        Modifier::MAIN_NAME
    )
}
