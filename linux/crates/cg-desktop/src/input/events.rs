#![allow(unsafe_code)]

use super::layout::{COMMAND, CONTROL, Layout, OPTION, SHIFT};
use super::{Input, InputError, LEFT_BUTTON, TextUse};
use cg_core::key_chord::KeyChord;
use cg_core::models::Point2D;
use objc2_app_kit::NSEvent;
use objc2_core_foundation::{CFRetained, CGPoint};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventFlags, CGEventSource, CGEventSourceStateID, CGEventTapLocation, CGEventType, CGMouseButton,
    CGScrollEventUnit,
};
use std::sync::{Mutex, PoisonError};
use std::time::Instant;

/// Marks what Skyplane sends, to tell it from what the user does. "CGLD" in ASCII.
pub const MARK: i64 = 0x4347_4C44;
/// How far apart the clicks of a double click may be.
const SAME_PLACE: f64 = 4.0;

/// Pointer and keyboard events, sent as if a device had made them.
pub struct Events {
    layout: Layout,
    state: Mutex<State>,
}

struct State {
    source: CFRetained<CGEventSource>,
    modifiers: CGEventFlags,
    /// The button that is held, and where it was last sent to.
    held: Option<(u32, Point2D)>,
    /// The last press: its button, place, time and number in a row of clicks.
    click: Option<(u32, Point2D, Instant, i64)>,
}

// SAFETY: an event source belongs to no thread, and the lock around it lets one use it at a time.
unsafe impl Send for State {}

impl Events {
    pub fn new() -> Result<Self, InputError> {
        // With a private state the user's own keys, such as a held Shift, do not change these events.
        let source = CGEventSource::new(CGEventSourceStateID::Private).ok_or_else(refused)?;
        CGEventSource::set_user_data(Some(&source), MARK);
        let state = State { source, modifiers: CGEventFlags::empty(), held: None, click: None };
        Ok(Self { layout: Layout::current(), state: Mutex::new(state) })
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl State {
    fn mouse(&self, kind: CGEventType, at: Point2D, button: CGMouseButton) -> Result<CFRetained<CGEvent>, InputError> {
        let event = CGEvent::new_mouse_event(Some(&self.source), kind, CGPoint::new(at.x, at.y), button);
        let event = event.ok_or_else(refused)?;
        CGEvent::set_flags(Some(&event), self.modifiers);
        Ok(event)
    }

    fn key(&self, code: u16, pressed: bool) -> Result<CFRetained<CGEvent>, InputError> {
        CGEvent::new_keyboard_event(Some(&self.source), code, pressed).ok_or_else(refused)
    }
}

impl Input for Events {
    fn move_to(&self, to: Point2D) -> Result<(), InputError> {
        let mut state = self.state();
        let from = pointer();
        let (kind, button) = match state.held {
            None => (CGEventType::MouseMoved, CGMouseButton::Left),
            Some((LEFT_BUTTON, _)) => (CGEventType::LeftMouseDragged, CGMouseButton::Left),
            Some(_) => (CGEventType::RightMouseDragged, CGMouseButton::Right),
        };
        let event = state.mouse(kind, to, button)?;
        // Some applications go by the distance and not by the place.
        CGEvent::set_integer_value_field(Some(&event), CGEventField::MouseEventDeltaX, (to.x - from.x).round() as i64);
        CGEvent::set_integer_value_field(Some(&event), CGEventField::MouseEventDeltaY, (to.y - from.y).round() as i64);
        post(&event);
        if let Some((_, at)) = &mut state.held {
            *at = to;
        }
        Ok(())
    }

    fn button(&self, button: u32, pressed: bool) -> Result<(), InputError> {
        let mut state = self.state();
        // A drag can end before the system has moved the pointer all the way.
        let at = state.held.filter(|(held, _)| !pressed && *held == button).map_or_else(pointer, |(_, at)| at);
        let now = Instant::now();
        if pressed {
            let is_next = |(last, place, time, _): &(u32, Point2D, Instant, i64)| {
                *last == button
                    && place.distance(at) <= SAME_PLACE
                    && (now - *time).as_secs_f64() <= NSEvent::doubleClickInterval()
            };
            let number = state.click.filter(is_next).map_or(1, |(_, _, _, number)| number + 1);
            state.click = Some((button, at, now, number));
        }
        let (kind, own) = match (button == LEFT_BUTTON, pressed) {
            (true, true) => (CGEventType::LeftMouseDown, CGMouseButton::Left),
            (true, false) => (CGEventType::LeftMouseUp, CGMouseButton::Left),
            (false, true) => (CGEventType::RightMouseDown, CGMouseButton::Right),
            (false, false) => (CGEventType::RightMouseUp, CGMouseButton::Right),
        };
        let event = state.mouse(kind, at, own)?;
        let number = state.click.map_or(1, |(_, _, _, number)| number);
        CGEvent::set_integer_value_field(Some(&event), CGEventField::MouseEventClickState, number);
        post(&event);
        state.held = pressed.then_some((button, at));
        Ok(())
    }

    fn scroll(&self, x: f64, y: f64) -> Result<(), InputError> {
        let state = self.state();
        // Here up and left are positive.
        let (down, right) = (-y.round() as i32, -x.round() as i32);
        let event = CGEvent::new_scroll_wheel_event2(Some(&state.source), CGScrollEventUnit::Pixel, 2, down, right, 0);
        let event = event.ok_or_else(refused)?;
        CGEvent::set_flags(Some(&event), state.modifiers);
        post(&event);
        Ok(())
    }

    fn key(&self, key: u32, pressed: bool) -> Result<(), InputError> {
        let mut state = self.state();
        let modifier = match key {
            COMMAND => CGEventFlags::MaskCommand,
            SHIFT => CGEventFlags::MaskShift,
            OPTION => CGEventFlags::MaskAlternate,
            CONTROL => CGEventFlags::MaskControl,
            _ => CGEventFlags::empty(),
        };
        state.modifiers.set(modifier, pressed);
        let code = u16::try_from(key).map_err(|_| InputError(format!("There is no key {key}")))?;
        let event = state.key(code, pressed)?;
        // The system itself adds what arrows and function keys carry.
        let own = CGEvent::flags(Some(&event)) & (CGEventFlags::MaskSecondaryFn | CGEventFlags::MaskNumericPad);
        CGEvent::set_flags(Some(&event), own | state.modifiers);
        post(&event);
        Ok(())
    }

    fn keys(&self, chord: &KeyChord) -> Option<Vec<u32>> {
        self.layout.keys(chord)
    }

    fn text_use(&self, _: char) -> TextUse {
        TextUse::Always
    }

    fn text(&self, text: &str) -> Result<(), InputError> {
        let state = self.state();
        let units: Vec<u16> = text.encode_utf16().collect();
        for pressed in [true, false] {
            let event = state.key(0, pressed)?;
            CGEvent::set_flags(Some(&event), CGEventFlags::empty());
            // SAFETY: the length is that of the text, which is copied.
            unsafe { CGEvent::keyboard_set_unicode_string(Some(&event), units.len() as _, units.as_ptr()) };
            post(&event);
        }
        Ok(())
    }
}

/// Where the pointer is now.
fn pointer() -> Point2D {
    let at = CGEvent::location(CGEvent::new(None).as_deref());
    Point2D::new(at.x, at.y)
}

fn post(event: &CGEvent) {
    CGEvent::post(CGEventTapLocation::HIDEventTap, Some(event));
}

fn refused() -> InputError {
    InputError("macOS did not take the event.".into())
}
