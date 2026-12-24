//! Characters that the user's layout lacks, on keys that it leaves without one.

use crate::keymap::layout;
use cg_desktop::input::{Given, SpareKeys};
use std::collections::HashSet;
use xkbcommon::xkb::{self, KEYMAP_FORMAT_TEXT_V1, Keycode, Keymap};

const LAYOUTS: [&str; 6] = ["us", "de", "fr", "jp", "br", "us,ru"];

fn text(names: &str) -> String {
    layout(names).get_as_string(KEYMAP_FORMAT_TEXT_V1)
}

fn read(text: &str) -> Keymap {
    let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    let map = Keymap::new_from_string(&context, text.to_owned(), KEYMAP_FORMAT_TEXT_V1, xkb::KEYMAP_COMPILE_NO_FLAGS);
    map.expect("the layout can be read")
}

/// What a key gives on its own, as a program finds out.
fn typed(map: &Keymap, key: u32) -> String {
    xkb::State::new(map).key_get_utf8(Keycode::new(key + 8))
}

fn symbols(map: &Keymap, key: u32) -> Vec<Vec<xkb::Keysym>> {
    let key = Keycode::new(key + 8);
    let levels =
        (0..map.num_layouts_for_key(key)).flat_map(|group| (0..map.num_levels_for_key(key, group)).map(move |l| (group, l)));
    levels.map(|(group, level)| map.key_get_syms_by_level(key, group, level).to_vec()).collect()
}

#[test]
fn every_layout_types_what_it_lacks_and_keeps_its_own_keys() {
    for names in LAYOUTS {
        let own = text(names);
        let (before, mut spare) = (read(&own), SpareKeys::new(own));
        let (mut used, mut last) = (HashSet::new(), String::new());
        for c in "—→’…日".chars() {
            assert!(spare.can_give(c), "{names} {c}");
            let given = spare.give(c).unwrap();
            last = given.layout.expect("it was not there yet");
            assert_eq!(typed(&read(&last), given.key), c.to_string(), "{names}");
            used.insert(given.key);
        }
        let after = read(&last);
        for key in (1..248).filter(|key| !used.contains(key)) {
            assert_eq!(symbols(&after, key), symbols(&before, key), "{names}: key {key}");
        }
        assert!(used.iter().all(|key| typed(&before, *key).is_empty()), "{names}");
    }
}

#[test]
fn a_character_stays_on_its_key_while_others_come() {
    let mut spare = SpareKeys::new(text("us"));
    let first = spare.give('—').unwrap();
    let next = spare.give('→').unwrap();
    assert_ne!(first.key, next.key);
    assert_eq!(spare.give('—'), Some(Given { key: first.key, layout: None }));
    assert_eq!(typed(&read(&next.layout.unwrap()), first.key), "—");
}

#[test]
fn its_own_layouts_are_told_from_those_of_the_user() {
    let own = text("us");
    let mut spare = SpareKeys::new(own.clone());
    assert!(!spare.are_used());
    let extended = spare.give('—').unwrap().layout.unwrap();
    assert!(spare.are_used() && spare.layout() == own);
    // The compositor writes the layout anew before it sends it back.
    assert!(SpareKeys::is_own(&read(&extended).get_as_string(KEYMAP_FORMAT_TEXT_V1)));
    assert!(!SpareKeys::is_own(&own));
}

#[test]
fn some_characters_have_no_key() {
    let spare = SpareKeys::new(text("us"));
    assert!(['😀', '\u{8}'].iter().all(|c| !spare.can_give(*c)));
    assert!(!SpareKeys::new("no layout".into()).can_give('—'));
}
