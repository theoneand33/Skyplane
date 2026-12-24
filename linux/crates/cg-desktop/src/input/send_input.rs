#![allow(unsafe_code)]

use super::{Input, InputError, LEFT_BUTTON, TextUse};
use cg_core::key_chord::{KeyChord, Modifier};
use cg_core::models::Point2D;
use std::collections::BTreeSet;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyboardLayout, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC, MOUSE_EVENT_FLAGS, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL,
    MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP,
    MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEINPUT, MapVirtualKeyW, VIRTUAL_KEY, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN,
    VK_END, VK_ESCAPE, VK_F1, VK_HOME, VK_INSERT, VK_LEFT, VK_LWIN, VK_MENU, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT,
    VK_SPACE, VK_TAB, VK_UP, VkKeyScanExW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetSystemMetrics, GetWindowThreadProcessId, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_SWAPBUTTON,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

/// Marks what Skyplane sends, to tell it from what the user does. "CGLD" in ASCII.
pub const MARK: usize = 0x4347_4C44;

/// One step of the wheel, and how far most programs scroll for it.
const STEP: f64 = 120.0;
const POINTS_PER_STEP: f64 = 100.0;

/// The keys whose code is the same on every keyboard.
const NAMED: &[(&str, VIRTUAL_KEY)] = &[
    ("return", VK_RETURN),
    ("tab", VK_TAB),
    ("space", VK_SPACE),
    ("backspace", VK_BACK),
    ("escape", VK_ESCAPE),
    ("insert", VK_INSERT),
    ("delete", VK_DELETE),
    ("home", VK_HOME),
    ("end", VK_END),
    ("pageup", VK_PRIOR),
    ("pagedown", VK_NEXT),
    ("left", VK_LEFT),
    ("right", VK_RIGHT),
    ("up", VK_UP),
    ("down", VK_DOWN),
];
/// Without a mark of their own these are keys of the number pad.
const EXTENDED: &[VIRTUAL_KEY] =
    &[VK_INSERT, VK_DELETE, VK_HOME, VK_END, VK_PRIOR, VK_NEXT, VK_LEFT, VK_RIGHT, VK_UP, VK_DOWN, VK_LWIN];

/// Pointer and keyboard events, sent as if a device had made them.
#[derive(Default)]
pub struct Events;

impl Input for Events {
    fn move_to(&self, to: Point2D) -> Result<(), InputError> {
        // SAFETY: only questions.
        let [left, top, width, height] = unsafe {
            [SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN].map(|what| GetSystemMetrics(what))
        };
        // All screens together are 65536 units wide and high. Rounded up, since the system rounds down.
        let units = |at: f64, start: i32, length: i32| {
            let (length, at) = (i64::from(length.max(1)), at.round() as i64 - i64::from(start));
            ((at.clamp(0, length - 1) * 65_536 + length - 1) / length) as i32
        };
        let flags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
        send(&[mouse(flags, units(to.x, left, width), units(to.y, top, height), 0)])
    }

    fn button(&self, button: u32, pressed: bool) -> Result<(), InputError> {
        // SAFETY: only a question.
        let is_swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
        // These are the buttons of the device, which a left-handed user has swapped.
        let flags = match ((button == LEFT_BUTTON) != is_swapped, pressed) {
            (true, true) => MOUSEEVENTF_LEFTDOWN,
            (true, false) => MOUSEEVENTF_LEFTUP,
            (false, true) => MOUSEEVENTF_RIGHTDOWN,
            (false, false) => MOUSEEVENTF_RIGHTUP,
        };
        send(&[mouse(flags, 0, 0, 0)])
    }

    fn scroll(&self, x: f64, y: f64) -> Result<(), InputError> {
        let turn = |points: f64| (points / POINTS_PER_STEP * STEP).round() as i32;
        // Here up is positive.
        let wheels = [(MOUSEEVENTF_WHEEL, turn(-y)), (MOUSEEVENTF_HWHEEL, turn(x))];
        let events: Vec<INPUT> =
            wheels.into_iter().filter(|(_, turn)| *turn != 0).map(|(wheel, turn)| mouse(wheel, 0, 0, turn)).collect();
        if events.is_empty() { Ok(()) } else { send(&events) }
    }

    fn key(&self, key: u32, pressed: bool) -> Result<(), InputError> {
        let code = VIRTUAL_KEY(u16::try_from(key).map_err(|_| InputError(format!("There is no key {key}")))?);
        let mut flags = KEYBD_EVENT_FLAGS::default();
        if EXTENDED.contains(&code) {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        if !pressed {
            flags |= KEYEVENTF_KEYUP;
        }
        // Some programs, such as games and remote desktops, go by this code.
        // SAFETY: only a question.
        let scan = unsafe { MapVirtualKeyW(key, MAPVK_VK_TO_VSC) } as u16;
        send(&[keyboard(code, scan, flags)])
    }

    fn keys(&self, chord: &KeyChord) -> Option<Vec<u32>> {
        let mut held: BTreeSet<Modifier> = chord.modifiers.clone();
        let key = match named(&chord.key) {
            Some(key) => key,
            None => {
                let (key, needed) = typed(&chord.key, !held.is_empty())?;
                held.extend(needed);
                key
            }
        };
        let modifier = |modifier| match modifier {
            Modifier::Ctrl => VK_CONTROL,
            Modifier::Shift => VK_SHIFT,
            Modifier::Alt => VK_MENU,
            Modifier::Meta => VK_LWIN,
        };
        Some(held.into_iter().map(modifier).chain([key]).map(|key| key.0.into()).collect())
    }

    fn text_use(&self, _: char) -> TextUse {
        TextUse::Always
    }

    fn text(&self, text: &str) -> Result<(), InputError> {
        let key = |unit, flags| keyboard(VIRTUAL_KEY::default(), unit, KEYEVENTF_UNICODE | flags);
        let events: Vec<INPUT> =
            text.encode_utf16().flat_map(|unit| [key(unit, KEYBD_EVENT_FLAGS::default()), key(unit, KEYEVENTF_KEYUP)]).collect();
        send(&events)
    }
}

pub(super) fn named(name: &str) -> Option<VIRTUAL_KEY> {
    let function = || name.strip_prefix('f')?.parse::<u16>().ok().map(|number| VIRTUAL_KEY(VK_F1.0 + number - 1));
    NAMED.iter().find(|(own, _)| *own == name).map(|(_, key)| *key).or_else(function)
}

/// The key that types a character on the keyboard layout of the front window, and the modifiers it needs.
fn typed(character: &str, is_shortcut: bool) -> Option<(VIRTUAL_KEY, Vec<Modifier>)> {
    let mut units = character.encode_utf16();
    let (Some(unit), None) = (units.next(), units.next()) else { return None };
    // SAFETY: only questions. Without a front window the answer is this thread's own layout.
    let found = unsafe {
        let layout = GetKeyboardLayout(GetWindowThreadProcessId(GetForegroundWindow(), None));
        VkKeyScanExW(unit, layout)
    };
    let [key, state] = found.to_le_bytes();
    // Bits beyond these are modifiers of single languages.
    if found == -1 || state > 0b111 {
        // On a Cyrillic keyboard, for one, shortcuts go by the Latin letter that the key has as well.
        let letter = character.chars().next().filter(|c| is_shortcut && c.is_ascii_alphanumeric())?;
        return Some((VIRTUAL_KEY(letter.to_ascii_uppercase() as u16), Vec::new()));
    }
    let needed = [(1, Modifier::Shift), (2, Modifier::Ctrl), (4, Modifier::Alt)];
    let needed = needed.into_iter().filter(|(bit, _)| state & bit != 0).map(|(_, modifier)| modifier).collect();
    Some((VIRTUAL_KEY(key.into()), needed))
}

fn mouse(flags: MOUSE_EVENT_FLAGS, x: i32, y: i32, turn: i32) -> INPUT {
    let mi = MOUSEINPUT { dx: x, dy: y, mouseData: turn.cast_unsigned(), dwFlags: flags, dwExtraInfo: MARK, time: 0 };
    INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi } }
}

fn keyboard(key: VIRTUAL_KEY, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    let ki = KEYBDINPUT { wVk: key, wScan: scan, dwFlags: flags, dwExtraInfo: MARK, time: 0 };
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } }
}

/// Sends an event that does nothing. The program with the latest input may bring windows to the front.
pub fn send_nothing() {
    let _ = send(&[mouse(MOUSE_EVENT_FLAGS::default(), 0, 0, 0)]);
}

fn send(events: &[INPUT]) -> Result<(), InputError> {
    // SAFETY: the events are complete, and their size is right.
    let sent = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::SendInput(events, size_of::<INPUT>() as i32) };
    if sent as usize == events.len() { Ok(()) } else { Err(InputError("Windows did not take the event.".into())) }
}
