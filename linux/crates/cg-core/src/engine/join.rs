//! When an action may follow another one of the same answer without a new look by the model.
//!
//! The first action changed the picture on purpose, so the picture cannot show that the second one is
//! still right. What must hold instead is read from the desktop, after the same pause as before every
//! look at a result: the same window in front, no new dialog or menu, and
//!
//! - for keys, that the field which was meant has them, and for Enter after a text, that no list of
//!   suggestions opened,
//! - for a click, that the same control is still at that place, on a screen that looks as it did,
//! - for a click after a click, also that the first one opened, closed and moved nothing,
//! - for a key after a key, that nothing opened or closed, and unless both only navigate, that the same field has them,
//! - for a text after Return, that Return has emptied the field, as in a list that takes one item after the other,
//! - for a text after Tab, that another field has the keyboard now, and that it is empty,
//! - for a key or a text after a wait or a mere move of the pointer, that the screen is still the one that the model saw.
//!
//! Of a large window, such as a web page, only a part is read: the upper levels first, and with everything the
//! number of its own parts. So the read part shows that a control is still there, and what opens changes that
//! part or the number of parts that were not read.
//!
//! The place of a [`Page`](crate::controls::Page) in its window is not known, so nothing on it can be found by
//! the place of a click. There, what was clicked is what the click gave the keyboard to or ticked, if it can be at that place,
//! and the next target is right if all of the page was read and there is still exactly the same to click.
//!
//! Where that cannot be shown, the model looks again. A password field, a password manager or a system
//! prompt blocks the look itself.

use super::EngineConfig;
use super::fence::{difference, same_geometry};
use crate::controls::{Control, Controls, Focused};
use crate::coordinates::{ImageMapping, hash_distance};
use crate::key_chord::{KeyChord, Modifier};
use crate::models::{DesktopAction, DesktopActionKind as Kind, Field, Ground, ScreenFrame};
use crate::ports::Selection;

/// Roles that a click opens something with, perhaps only after the look between two actions.
const OPENERS: &[&str] = &["combo box", "link", "list item", "menu", "menu item", "page tab", "push button menu"];

const UNREAD: &str = "the controls of the window could not be read";

/// Whether `next` can rest on the same screen as `last`, going by what the two are.
pub(super) fn can_follow(last: &DesktopAction, next: &DesktopAction) -> bool {
    match (last.kind, next.kind) {
        _ if next.named.is_some() => next.kind == Kind::Click && brings_up(last.kind),
        _ if gives_field(last, next) => true,
        (Kind::Click, Kind::TypeText) => true,
        (Kind::Click, Kind::PressKey) => selects_all(next),
        (Kind::PressKey, Kind::TypeText) => selects_all(last) || is_return(last) || is_tab(last),
        // Nobody has seen yet which field Tab went to, so no other key may lead on to one that writes there.
        (Kind::PressKey, Kind::PressKey) if goes_by_tab(last) => goes_by_tab(next),
        (Kind::PressKey, Kind::PressKey) => (stays_in_window(last) || selects_all(last)) && stays_in_window(next),
        (Kind::Move | Kind::Wait, Kind::Click | Kind::PressKey | Kind::TypeText) => true,
        (Kind::TypeText, Kind::PressKey) => stays_in_field(last) && (confirms_text(next) || is_main(next, "s")),
        (Kind::TypeText, Kind::Click) => stays_in_field(last),
        // The same place again would undo the first click, or do it twice.
        (Kind::Click, Kind::Click) => last.start() != next.start(),
        _ => false,
    }
}

/// A new line can send a form, and a tab leaves the field.
pub(super) fn stays_in_field(typing: &DesktopAction) -> bool {
    !typing.text.as_deref().unwrap_or_default().contains(['\n', '\r', '\t'])
}

/// Whether something that is not on the screen yet can come of it.
fn brings_up(kind: Kind) -> bool {
    use Kind::{Click, DoubleClick, FocusApp, OpenApp, PressKey, RightClick, TypeText};
    matches!(kind, Click | DoubleClick | RightClick | PressKey | TypeText | OpenApp | FocusApp)
}

/// Whether `last` is a shortcut that is expected to give a field the keyboard, in which `next` writes.
pub(super) fn gives_field(last: &DesktopAction, next: &DesktopAction) -> bool {
    let is_shortcut = || chord(last).is_some_and(|chord| !chord.modifiers.is_empty()) && !selects_all(last);
    last.kind == Kind::PressKey && next.kind == Kind::TypeText && is_shortcut()
}

/// Whether another field has the keyboard `now` than `then`.
pub(super) fn got_field(then: &ScreenFrame, now: &ScreenFrame) -> bool {
    focused(now).is_some_and(|field| focused(then).map(|before| &before.id) != Some(&field.id))
}

/// Whether the text that the user named after `last` goes where it was meant to: `now` another field has the keyboard, or
/// the one that `last` was about still has it. An application can take its time to move the keyboard.
pub(super) fn is_field_for(last: Step<'_>, next: &DesktopAction, now: &ScreenFrame) -> bool {
    got_field(last.on, now)
        || match last.action.kind {
            Kind::Click => focused(now).is_some_and(|field| is_at(field, last.action, now)),
            Kind::TypeText | Kind::PressKey => !gives_field(last.action, next) && keeps_field(last.on, now),
            _ => false,
        }
}

/// Whether `click` has just given the keyboard to the field that it was meant for.
pub(super) fn was_given_field(click: &Step<'_>, now: &ScreenFrame) -> bool {
    click.action.kind == Kind::Click
        && got_field(click.on, now)
        && focused(now).is_some_and(|field| {
            is_at(field, click.action, now) || given_focus(click, now).is_some_and(|given| given.id == field.id)
        })
}

/// Whether `click` was meant for the field that had the keyboard already.
pub(super) fn had_keyboard(click: &Step<'_>) -> bool {
    click.action.kind == Kind::Click && click.action.named.is_some() && has_keyboard(click.on, click.action)
}

/// Whether the control that `click` is meant for is the field with the keyboard.
pub(super) fn has_keyboard(frame: &ScreenFrame, click: &DesktopAction) -> bool {
    let place = control_at(frame, click).and_then(|control| control.place);
    place.is_some() && focused(frame).is_some_and(|field| field.place == place)
}

/// Whether a dialog, a menu, a list or a window opened or closed.
pub(super) fn has_opened(then: &ScreenFrame, now: &ScreenFrame) -> bool {
    let open = |frame: &ScreenFrame| frame.ground.as_ref().map(|ground| (ground.window.clone(), ground.popups, ground.lists));
    open(then) != open(now)
}

fn confirms_text(press: &DesktopAction) -> bool {
    chord(press).is_some_and(|chord| chord.modifiers.is_empty() && ["return", "tab"].contains(&chord.key.as_str()))
}

/// Whether it can press the button that has the keyboard, which nobody is asked about. A text does so with a new line, and
/// with nothing but spaces.
pub(super) fn activates(action: &DesktopAction) -> bool {
    let text = action.text.as_deref().filter(|_| action.kind == Kind::TypeText);
    text.is_some_and(|text| text.contains(['\n', '\r']) || text.trim().is_empty())
        || chord(action).is_some_and(|chord| ["return", "space"].contains(&chord.key.as_str()))
}

fn is_return(press: &DesktopAction) -> bool {
    chord(press).is_some_and(|chord| chord.key == "return" && chord.modifiers.is_empty())
}

/// Whether it only goes from one place to another, such as an arrow or Tab. With Shift it can also select.
pub(super) fn navigates(chord: &KeyChord) -> bool {
    const KEYS: &[&str] = &["up", "down", "left", "right", "tab", "pageup", "pagedown", "home", "end"];
    KEYS.contains(&chord.key.as_str()) && is_plain(chord)
}

/// Whether it changes the text of a field, one character at a time.
pub(super) fn writes(press: &DesktopAction) -> bool {
    chord(press).is_some_and(|chord| {
        let removes = ["backspace", "delete"].contains(&chord.key.as_str()) && chord.modifiers.is_empty();
        removes || chord.key.chars().count() == 1 && is_plain(&chord)
    })
}

fn is_tab(press: &DesktopAction) -> bool {
    chord(press).is_some_and(|chord| chord.key == "tab" && chord.modifiers.is_empty())
}

/// Also backwards.
fn goes_by_tab(press: &DesktopAction) -> bool {
    chord(press).is_some_and(|chord| chord.key == "tab" && is_plain(&chord))
}

fn is_plain(chord: &KeyChord) -> bool {
    chord.modifiers.iter().all(|held| *held == Modifier::Shift)
}

/// Whether it is a key that is not meant to open, close or confirm anything.
fn stays_in_window(press: &DesktopAction) -> bool {
    writes(press) || chord(press).is_some_and(|chord| navigates(&chord))
}

pub(super) fn selects_all(press: &DesktopAction) -> bool {
    is_main(press, "a")
}

/// Whether it is this key with Ctrl, or Cmd on macOS.
fn is_main(press: &DesktopAction, key: &str) -> bool {
    chord(press).is_some_and(|chord| chord.key == key && chord.modifiers == [Modifier::MAIN].into())
}

/// Whether `next` is a text that replaces all of the field which had the keyboard before `last` selected it. Not if all of
/// it was selected before: then nothing would show when the application has carried out `last`.
pub(super) fn types_over(last: Step<'_>, next: &DesktopAction) -> bool {
    let is_pair = last.action.kind == Kind::PressKey && selects_all(last.action) && next.kind == Kind::TypeText;
    is_pair && focused(last.on).is_some_and(|field| !field.is_selected)
}

/// Whether all of the field that had the keyboard on `then` is selected, and it still has the keyboard.
pub(super) fn is_selected(then: &ScreenFrame, now: &Selection) -> bool {
    now.is_whole && has_keys(then, now)
}

/// Whether the field that had the keyboard on `then` still has it, whatever is selected there.
pub(super) fn has_keys(then: &ScreenFrame, now: &Selection) -> bool {
    let is_there =
        |ground: &Ground| ground.window == now.window && ground.field.as_ref().is_some_and(|field| field.id == now.field);
    then.ground.as_ref().is_some_and(is_there)
}

pub(super) fn undoes(press: &DesktopAction) -> bool {
    chord(press).is_some_and(|chord| chord.key == "z" && chord.modifiers == [Modifier::MAIN].into())
}

pub(super) fn chord(press: &DesktopAction) -> Option<KeyChord> {
    KeyChord::parse(press.key.as_deref()?, &press.modifiers)
}

/// The action that ran last, and the screen it was judged on.
#[derive(Clone, Copy)]
pub(super) struct Step<'a> {
    pub action: &'a DesktopAction,
    pub on: &'a ScreenFrame,
}

/// Why an action must not follow.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Objection {
    pub reason: String,
    /// The application may only be late: it has not moved the keyboard yet, or did not answer in time. So another
    /// look can show that the action is right after all.
    pub may_pass: bool,
}

impl Objection {
    fn lasting(reason: impl Into<String>) -> Self {
        Self { reason: reason.into(), may_pass: false }
    }

    fn passing(reason: impl Into<String>) -> Self {
        Self { reason: reason.into(), may_pass: true }
    }
}

/// Why `next` must not run on the screen `now`, right after `last`. `seen` is what the model decided on.
pub(super) fn objection(
    seen: &ScreenFrame,
    last: Step<'_>,
    next: &DesktopAction,
    now: &ScreenFrame,
    config: &EngineConfig,
) -> Option<Objection> {
    let because = |reason: &str| Some(Objection::lasting(reason));
    let for_now = |reason: &str| Some(Objection::passing(reason));
    if !can_follow(last.action, next) {
        return because("it needs a new look");
    }
    if let Some(reason) = lost_ground(last.on, now) {
        return because(reason);
    }
    match (last.action.kind, next.kind) {
        (Kind::Move | Kind::Wait, Kind::PressKey | Kind::TypeText) => {
            if has_opened(seen, now) {
                return because("something opened or closed");
            }
            let field = |frame| focused(frame).map(|field| &field.id);
            let moved = || (field(seen) != field(now)).then(|| "another field has the keyboard".to_owned());
            return difference(seen, now, 0.0, false, config).or_else(moved).map(Objection::lasting);
        }
        (Kind::PressKey, Kind::PressKey) => {
            let navigates = |press| chord(press).is_some_and(|chord| navigates(&chord));
            let is_right = navigates(last.action) && navigates(next) || keeps_field(last.on, now);
            return if has_opened(last.on, now) {
                because("something opened or closed")
            } else {
                (!is_right).then(|| Objection::lasting("it is not certain which field has the keyboard"))
            };
        }
        (Kind::PressKey, Kind::TypeText) if is_return(last.action) => {
            return (!was_emptied(last.on, now)).then(|| Objection::lasting("nothing shows that Return took the text"));
        }
        (Kind::PressKey, Kind::TypeText) if is_tab(last.action) => {
            let is_empty = focused(now).is_some_and(|field| field.text.as_deref() == Some(""));
            let is_next = got_field(last.on, now) && is_empty;
            return (!is_next).then(|| Objection::lasting("nothing shows that Tab went to an empty field"));
        }
        _ => {}
    }
    if (next.kind == Kind::Click || last.action.kind == Kind::TypeText) && is_unread(last.on, now) {
        return for_now(UNREAD);
    }
    if next.kind == Kind::Click {
        if let Some(reason) = difference(seen, now, 0.0, false, config) {
            return because(&reason);
        }
        if last.action.kind == Kind::Click
            && let Some(objection) = rearranged(&last, now)
        {
            return Some(objection);
        }
        let target = |frame: &ScreenFrame| Some(control_at(frame, next)?.clone());
        let (was, is) = (target(seen), target(now));
        let is_same = match (&was, &is) {
            (Some(was), Some(is)) => was.is_same(is),
            (None, None) => is_same_page(seen, now),
            _ => false,
        };
        return (!is_same).then(|| Objection::lasting("its target cannot be told for certain"));
    }
    if last.action.kind == Kind::TypeText {
        // Enter or Tab could take a suggestion that nobody has read.
        let (Some(was), Some(is)) = (&last.on.controls, &now.controls) else { return because(UNREAD) };
        // Suggestions open next to the field, so that has to be in the part that was read.
        if !is.is_whole() && !focused(now).is_some_and(|field| was_read(field, is)) {
            return because("the field is in a part of the window that was not read");
        }
        let lists = |frame: &ScreenFrame| frame.ground.as_ref().map_or(0, |ground| ground.lists);
        if lists(now) > lists(last.on)
            || is.unread != was.unread
            || hash_distance(last.on.perceptual_hash, now.perceptual_hash) > config.max_hash_delta
        {
            return because("more than the text appeared, such as suggestions");
        }
    }
    let Some(field) = focused(now) else { return for_now("no text field is known to have the keyboard") };
    let is_meant = match last.action.kind {
        Kind::Click if field.place.is_none() => {
            // A field that had the keyboard before keeps it as well when the click goes to a toolbar.
            let Some(given) = given_focus(&last, now) else {
                return for_now("it is not known whether the click reached the field");
            };
            given.id == field.id
        }
        Kind::Click => is_at(field, last.action, now),
        _ => keeps_field(last.on, now),
    };
    // A click can still be on its way to the field. Nothing else is to move the keyboard.
    let may_pass = last.action.kind == Kind::Click;
    (!is_meant).then(|| Objection { reason: "another field has the keyboard".into(), may_pass })
}

/// Whether the window of `then`, or the page inside, did not tell in time what is in it `now`.
fn is_unread(then: &ScreenFrame, now: &ScreenFrame) -> bool {
    let has_page = |frame: &ScreenFrame| frame.controls.as_ref().is_some_and(|controls| controls.page.is_some());
    then.controls.is_some() && now.controls.is_none() || has_page(then) && !has_page(now)
}

/// Whether `field` is in the part of its window that was read, or of the page inside.
fn was_read(field: &Field, controls: &Controls) -> bool {
    let is_on_page = || {
        let focused = controls.page.as_ref().and_then(|page| page.focused.as_ref());
        focused.is_some_and(|focused| focused.id == field.id && focused.place.is_some())
    };
    field.place.is_some() && controls.named.iter().any(|named| named.place == field.place) || is_on_page()
}

/// What shows that a click opened, closed or moved something, or may still do so.
fn rearranged(click: &Step<'_>, now: &ScreenFrame) -> Option<Objection> {
    let (Some(was), Some(is)) = (&click.on.controls, &now.controls) else { return Some(Objection::lasting(UNREAD)) };
    let role = control_at(click.on, click.action).map(|control| &control.role);
    let role = role.or_else(|| given_focus(click, now).filter(|given| given.takes_clicks()).map(|given| &given.role));
    let Some(role) = role else {
        // Only on a page the keyboard tells it, once it is there.
        return Some(Objection { reason: "it is not known what was clicked".into(), may_pass: is.page.is_some() });
    };
    if OPENERS.contains(&role.as_str()) {
        return Some(Objection::lasting("what was clicked can open something"));
    }
    let open = |frame: &ScreenFrame| frame.ground.as_ref().map(|ground| (ground.popups, ground.lists));
    // Names may change, as from "Play" to "Pause", and so may texts such as "2 selected".
    let same = open(click.on) == open(now) && was.unread == is.unread && was.has_same_places(is);
    (!same).then(|| Objection::lasting("something opened, closed or moved"))
}

/// What the click reached on the page: it can be where the click was, and it has the keyboard now but did not
/// before, or was ticked or unticked. If neither changed, the click can have gone elsewhere.
fn given_focus<'f>(click: &Step<'_>, now: &'f ScreenFrame) -> Option<&'f Focused> {
    let before = click.on.controls.as_ref()?.page.as_ref()?;
    let at = ImageMapping::from(click.on).to_screen(click.action.start()?);
    let given = now.controls.as_ref()?.focused_near(at)?;
    let is_new = before.focused.as_ref().is_none_or(|before| (&before.id, before.is_on) != (&given.id, given.is_on));
    is_new.then_some(given)
}

/// Whether both have a page, with the same to click on it and around it. All of it has to be read, since the
/// target could be in the rest.
fn is_same_page(then: &ScreenFrame, now: &ScreenFrame) -> bool {
    let (Some(was), Some(is)) = (&then.controls, &now.controls) else { return false };
    was.page.is_some() && is.page.is_some() && was.is_whole() && is.is_whole() && was.has_same_targets(is)
}

/// What shows that the keys and the pointer no longer reach the window of `then`, or may not.
pub(super) fn lost_ground(then: &ScreenFrame, now: &ScreenFrame) -> Option<&'static str> {
    if let Some(reason) = other_window(then, now) {
        return Some(reason);
    }
    if !same_geometry(then, now) {
        return Some("the display changed");
    }
    let popups = |frame: &ScreenFrame| frame.ground.as_ref().map_or(0, |ground| ground.popups);
    (popups(now) > popups(then)).then_some("a dialog or a menu opened")
}

/// What shows that the window of `then` is no longer in front, or may not be.
pub(super) fn other_window(then: &ScreenFrame, now: &ScreenFrame) -> Option<&'static str> {
    let (Some(was), Some(is)) = (&then.ground, &now.ground) else { return Some("the front window is not known") };
    let is_other = was.window != is.window || then.frontmost_app_id != now.frontmost_app_id;
    is_other.then_some("another window came to the front")
}

/// Whether the field that had the keys on `then` still has them.
pub(super) fn keeps_field(then: &ScreenFrame, now: &ScreenFrame) -> bool {
    let (was, is) = (focused(then), focused(now));
    was.is_some() && was.map(|field| &field.id) == is.map(|field| &field.id)
}

/// What was and what is written in the field that has the keyboard on both.
fn texts<'f>(then: &'f ScreenFrame, now: &'f ScreenFrame) -> Option<(&'f str, &'f str)> {
    let text = |frame: &'f ScreenFrame| focused(frame)?.text.as_deref();
    text(then).zip(text(now)).filter(|_| keeps_field(then, now))
}

/// Whether the key press `last` can be seen in the text of its field.
pub(super) fn has_edited(last: Step<'_>, now: &ScreenFrame) -> bool {
    last.action.kind == Kind::PressKey && texts(last.on, now).is_some_and(|(was, is)| was != is)
}

fn was_emptied(then: &ScreenFrame, now: &ScreenFrame) -> bool {
    texts(then, now).is_some_and(|(was, is)| !was.is_empty() && is.is_empty())
}

pub(super) fn focused(frame: &ScreenFrame) -> Option<&Field> {
    frame.ground.as_ref()?.field.as_ref()
}

pub(super) fn control_at<'f>(frame: &'f ScreenFrame, action: &DesktopAction) -> Option<&'f Control> {
    frame.controls.as_ref()?.at(ImageMapping::from(frame).to_screen(action.start()?))
}

fn is_at(field: &Field, click: &DesktopAction, frame: &ScreenFrame) -> bool {
    click.start().is_some_and(|pixel| field.place.is_some_and(|place| place.contains(ImageMapping::from(frame).to_screen(pixel))))
}
