#![allow(unsafe_code)]

use cg_core::key_chord::{KeyChord, Modifier};
use dispatch2::run_on_main;
use objc2_core_foundation::{CFData, CFRetained, CFString};
use std::collections::{BTreeSet, HashMap};
use std::ffi::c_void;
use std::ptr::NonNull;

pub const COMMAND: u32 = 55;
pub const SHIFT: u32 = 56;
pub const OPTION: u32 = 58;
pub const CONTROL: u32 = 59;

/// The keys that type characters are below this code.
const CHARACTER_KEYS: std::ops::Range<u16> = 0..51;
/// The keys whose code is the same on every keyboard.
const NAMED: &[(&str, u32)] = &[
    ("return", 36),
    ("tab", 48),
    ("space", 49),
    ("backspace", 51),
    ("escape", 53),
    ("home", 115),
    ("pageup", 116),
    ("delete", 117),
    ("end", 119),
    ("pagedown", 121),
    ("left", 123),
    ("right", 124),
    ("down", 125),
    ("up", 126),
    ("f1", 122),
    ("f2", 120),
    ("f3", 99),
    ("f4", 118),
    ("f5", 96),
    ("f6", 97),
    ("f7", 98),
    ("f8", 100),
    ("f9", 101),
    ("f10", 109),
    ("f11", 103),
    ("f12", 111),
];

/// The modifiers as `UCKeyTranslate` takes them.
const WITH_COMMAND: u32 = 1;
const WITH_SHIFT: u32 = 2;
const WITH_OPTION: u32 = 8;

type Typed = HashMap<String, (u32, &'static [Modifier])>;

/// The user's keyboard layout: which key types a character, and with which modifiers.
#[derive(Debug, Default)]
pub struct Layout {
    plain: Typed,
    /// While Command is held some layouts type others: Cyrillic ones have Latin letters then.
    with_command: Typed,
}

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    static kTISPropertyUnicodeKeyLayoutData: &'static CFString;
    fn TISCopyCurrentKeyboardLayoutInputSource() -> *mut c_void;
    fn TISGetInputSourceProperty(source: *mut c_void, key: &CFString) -> *const CFData;
    fn LMGetKbdType() -> u8;
    fn UCKeyTranslate(
        layout: *const u8,
        key: u16,
        action: u16,
        modifiers: u32,
        keyboard: u32,
        options: u32,
        dead_keys: *mut u32,
        most: usize,
        length: *mut usize,
        text: *mut u16,
    ) -> i32;
    fn CFRelease(object: *mut c_void);
}

impl Layout {
    /// The one in use now. The system tells it only on the main thread.
    pub fn current() -> Self {
        run_on_main(|_| {
            // SAFETY: the input source is released after its data, which is kept on its own. The data
            // is null for an input source without a layout.
            let data = unsafe {
                let source = TISCopyCurrentKeyboardLayoutInputSource();
                if source.is_null() {
                    return Self::default();
                }
                let data = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData);
                let data = NonNull::new(data.cast_mut()).map(|data| CFRetained::retain(data));
                CFRelease(source);
                data
            };
            let Some(data) = data else { return Self::default() };
            Self { plain: typed(&data, 0), with_command: typed(&data, WITH_COMMAND) }
        })
    }

    /// The keys to hold for a chord, modifiers first.
    pub fn keys(&self, chord: &KeyChord) -> Option<Vec<u32>> {
        let mut held: BTreeSet<Modifier> = chord.modifiers.clone();
        let key = if let Some((_, code)) = NAMED.iter().find(|(name, _)| *name == chord.key) {
            *code
        } else {
            let with_command = held.contains(&Modifier::Meta).then(|| self.with_command.get(&chord.key)).flatten();
            // Command can switch Shift off, and then nothing types a plus with both.
            let (code, needed) = with_command.or_else(|| self.plain.get(&chord.key))?;
            held.extend(*needed);
            *code
        };
        let modifier = |modifier| match modifier {
            Modifier::Ctrl => CONTROL,
            Modifier::Shift => SHIFT,
            Modifier::Alt => OPTION,
            Modifier::Meta => COMMAND,
        };
        Some(held.into_iter().map(modifier).chain([key]).collect())
    }
}

/// What every key types while `held` is. Fewer modifiers go first.
fn typed(layout: &CFData, held: u32) -> Typed {
    let mut typed = Typed::new();
    let ways: [(u32, &[Modifier]); 4] = [
        (0, &[]),
        (WITH_SHIFT, &[Modifier::Shift]),
        (WITH_OPTION, &[Modifier::Alt]),
        (WITH_SHIFT | WITH_OPTION, &[Modifier::Shift, Modifier::Alt]),
    ];
    for (state, modifiers) in ways {
        for key in CHARACTER_KEYS {
            if let Some(text) = translate(layout, key, held | state) {
                typed.entry(text).or_insert((key.into(), modifiers));
            }
        }
    }
    typed
}

fn translate(layout: &CFData, key: u16, modifiers: u32) -> Option<String> {
    const PRESSED: u16 = 0;
    const WITHOUT_DEAD_KEYS: u32 = 1;
    let (mut dead_keys, mut length, mut text) = (0, 0, [0; 8]);
    // SAFETY: the system made the layout, and the other pointers have room for what is written.
    let status = unsafe {
        UCKeyTranslate(
            layout.byte_ptr(),
            key,
            PRESSED,
            modifiers,
            LMGetKbdType().into(),
            WITHOUT_DEAD_KEYS,
            &raw mut dead_keys,
            text.len(),
            &raw mut length,
            text.as_mut_ptr(),
        )
    };
    let text = String::from_utf16(text.get(..length)?).ok()?;
    (status == 0 && !text.is_empty() && !text.chars().any(char::is_control)).then_some(text)
}
