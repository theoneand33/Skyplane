use cg_core::key_chord::KeyChord;
use cg_desktop::input::{Events, Input};

const SHIFT: u32 = 0x10;
const CTRL: u32 = 0x11;
const ALT: u32 = 0x12;
const WINDOWS: u32 = 0x5B;

#[test]
fn every_shortcut_has_its_keys() {
    let keys = |chord: &str| Events.keys(&KeyChord::parse(chord, &[]).unwrap());
    assert_eq!(keys("ctrl+c"), Some(vec![CTRL, u32::from(b'C')]));
    assert_eq!(keys("alt+f4"), Some(vec![ALT, 0x73]));
    assert_eq!(keys("win+shift+left"), Some(vec![SHIFT, WINDOWS, 0x25]));
    assert_eq!(keys("pageup"), Some(vec![0x21]));
    // Not on this keyboard, but the key that has it in shortcuts is.
    assert_eq!(keys("ctrl+я"), None);
}
