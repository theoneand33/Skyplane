use cg_core::key_chord::KeyChord;
use cg_desktop::input::Keymap;
use xkbcommon::xkb;

// Codes from linux/input-event-codes.h
const KEY_Q: u32 = 16;
const KEY_A: u32 = 30;
const KEY_1: u32 = 2;
const KEY_ENTER: u32 = 28;
const LEFT_SHIFT: u32 = 42;
const LEFT_CTRL: u32 = 29;

pub fn layout(names: &str) -> xkb::Keymap {
    let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    let map = xkb::Keymap::new_from_names(&context, "evdev", "pc105", names, "", None, xkb::KEYMAP_COMPILE_NO_FLAGS);
    map.expect("the system has the usual layouts")
}

fn keymap(names: &str) -> Keymap {
    // As text, the way a compositor sends it.
    Keymap::parse(layout(names).get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1)).unwrap()
}

fn keys(map: &Keymap, chord: &str, group: u32) -> Option<Vec<u32>> {
    map.keys(&KeyChord::parse(chord, &[]).unwrap(), group)
}

#[test]
fn characters_come_with_the_shift_they_need() {
    let us = keymap("us");
    assert_eq!(keys(&us, "a", 0), Some(vec![KEY_A]));
    assert_eq!(keys(&us, "!", 0), Some(vec![LEFT_SHIFT, KEY_1]));
    assert_eq!(keys(&us, "return", 0), Some(vec![KEY_ENTER]));
    assert_eq!(keys(&us, "ctrl+shift+a", 0), Some(vec![LEFT_CTRL, LEFT_SHIFT, KEY_A]));
    assert_eq!(keys(&us, "\u{20ac}", 0), None);
}

#[test]
fn the_layout_in_use_decides() {
    let both = keymap("us,fr");
    assert_eq!(keys(&both, "a", 0), Some(vec![KEY_A]));
    assert_eq!(keys(&both, "a", 1), Some(vec![KEY_Q]));
    assert_eq!(keys(&both, "return", 1), Some(vec![KEY_ENTER]));
}

#[test]
fn alt_gr_characters_are_found() {
    let found = keys(&keymap("de"), "\u{20ac}", 0).unwrap();
    // Several keys can stand for AltGr, so what counts is the character they give.
    let mut state = xkb::State::new(&layout("de"));
    let codes: Vec<_> = found.iter().map(|key| xkb::Keycode::new(key + 8)).collect();
    for code in &codes {
        state.update_key(*code, xkb::KeyDirection::Down);
    }
    assert_eq!(state.key_get_utf8(codes[1]), "\u{20ac}");
    assert_eq!(found.len(), 2);
}

#[test]
fn modifier_keys_are_known_by_what_they_hold() {
    let us = keymap("us");
    assert_eq!([LEFT_SHIFT, LEFT_CTRL, KEY_A].map(|key| us.modifier(key)), [1, 4, 0]);
}
