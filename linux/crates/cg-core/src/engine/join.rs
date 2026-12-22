//! When an action may follow another one of the same answer without a new look by the model.
//!
//! The first action changed the picture on purpose, so the picture cannot show that the second one is
//! still right. What must hold instead is read from the desktop, after the same pause as before every
//! look at a result: the same window in front, no new dialog or menu, and
//!
//! - for keys, that the field which was meant has them,
//! - for a click, that the same control is still at that place, on a screen that looks as it did.
//!
//! Where that cannot be shown, the model looks again. A password field, a password manager or a system
//! prompt blocks the look itself.

use super::fence::{difference, same_geometry};
use super::{EngineConfig, Shared};
use crate::controls::Control;
use crate::coordinates::ImageMapping;
use crate::key_chord::{KeyChord, Modifier};
use crate::models::{DesktopAction, DesktopActionKind as Kind, Field, ScreenFrame};

/// Whether `next` can rest on the same screen as `last`, going by what the two are.
pub(super) fn can_follow(last: &DesktopAction, next: &DesktopAction) -> bool {
    match (last.kind, next.kind) {
        (Kind::Click, Kind::TypeText) => true,
        (Kind::Click, Kind::PressKey) => selects_all(next),
        (Kind::PressKey, Kind::TypeText) => selects_all(last),
        (Kind::TypeText, Kind::PressKey) => stays_in_field(last) && confirms_text(next),
        (Kind::TypeText, Kind::Click) => stays_in_field(last),
        _ => false,
    }
}

/// A new line can send a form, and a tab leaves the field.
fn stays_in_field(typing: &DesktopAction) -> bool {
    !typing.text.as_deref().unwrap_or_default().contains(['\n', '\r', '\t'])
}

fn confirms_text(press: &DesktopAction) -> bool {
    chord(press).is_some_and(|chord| chord.modifiers.is_empty() && ["return", "tab"].contains(&chord.key.as_str()))
}

fn selects_all(press: &DesktopAction) -> bool {
    chord(press).is_some_and(|chord| chord.key == "a" && chord.modifiers == [Modifier::MAIN].into())
}

fn chord(press: &DesktopAction) -> Option<KeyChord> {
    KeyChord::parse(press.key.as_deref()?, &press.modifiers)
}

/// The action that ran last, and the screen it was judged on.
pub(super) struct Step<'a> {
    pub action: &'a DesktopAction,
    pub on: &'a ScreenFrame,
}

/// Why `next` must not run on the screen `now`, right after `last`. `seen` is what the model decided on.
pub(super) fn objection(
    seen: &ScreenFrame,
    last: Step<'_>,
    next: &DesktopAction,
    now: &ScreenFrame,
    config: &EngineConfig,
) -> Option<String> {
    let because = |reason: &str| Some(reason.to_owned());
    if !can_follow(last.action, next) {
        return because("it needs a new look");
    }
    let (Some(was), Some(is)) = (&last.on.ground, &now.ground) else { return because("the front window is not known") };
    if was.window != is.window || last.on.frontmost_app_id != now.frontmost_app_id {
        return because("another window came to the front");
    }
    if !same_geometry(last.on, now) {
        return because("the display changed");
    }
    if is.popups > was.popups {
        return because("a dialog or a menu opened");
    }
    if next.kind == Kind::Click {
        if let Some(reason) = difference(seen, now, 0.0, config) {
            return Some(reason);
        }
        let target = |frame: &ScreenFrame| Some(control_at(frame, next)?.clone());
        let (was, is) = (target(seen), target(now));
        return (is.is_none() || was != is).then(|| "its target cannot be told for certain".to_owned());
    }
    let Some(field) = &is.field else { return because("no text field is known to have the keyboard") };
    let is_meant = match last.action.kind {
        Kind::Click => is_at(field, last.action, now),
        _ => was.field.as_ref().is_some_and(|was| was.id == field.id),
    };
    (!is_meant).then(|| "another field has the keyboard".to_owned())
}

fn control_at<'f>(frame: &'f ScreenFrame, action: &DesktopAction) -> Option<&'f Control> {
    frame.controls.as_ref()?.at(ImageMapping::from(frame).to_screen(action.start()?))
}

fn is_at(field: &Field, click: &DesktopAction, frame: &ScreenFrame) -> bool {
    click.start().is_some_and(|pixel| field.place.contains(ImageMapping::from(frame).to_screen(pixel)))
}

impl Shared {
    /// Whether the field that had the keys on `then` still has them.
    pub(super) fn keeps_field(then: &ScreenFrame, now: &ScreenFrame) -> bool {
        let field = |frame: &ScreenFrame| frame.ground.as_ref().and_then(|ground| Some(ground.field.as_ref()?.id.clone()));
        field(then).is_some() && field(then) == field(now)
    }
}
