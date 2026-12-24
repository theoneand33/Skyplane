//! Keys for characters that the user's keyboard layout lacks.

use super::keymap::{EVDEV_OFFSET, compile, symbol_of};
use std::collections::VecDeque;
use xkbcommon::xkb::{Keycode, Keymap, Keysym, keysym_to_utf32};

/// The keys that Japanese and Brazilian keyboards have beside the usual ones: Yen, Ro, Katakana and Hiragana.
/// Chromium ignores keys that no real keyboard has, and shortcuts are often on those that have a function.
const CANDIDATES: [u32; 4] = [124, 89, 90, 91];
/// How the part of a keymap with the symbols is called that was made here.
const OWN: &str = "xkb_symbols \"skyplane\"";

/// The keys of a layout that type no character there, and what they were given instead.
#[derive(Debug, Default)]
pub struct SpareKeys {
    /// The user's layout, in XKB's text format.
    layout: String,
    /// The one that was given a character last is at the end.
    keys: VecDeque<Spare>,
}

#[derive(Debug)]
struct Spare {
    code: u32,
    name: String,
    gives: Option<Keysym>,
}

/// The key for a character.
#[derive(Debug, PartialEq, Eq)]
pub struct Given {
    pub key: u32,
    /// The layout that has it there, unless the last one did already.
    pub layout: Option<String>,
}

impl SpareKeys {
    /// For a keymap in XKB's text format, as compositors send it.
    pub fn new(layout: String) -> Self {
        let keys = compile(layout.clone()).map(|map| CANDIDATES.iter().filter_map(|code| Spare::on(&map, *code)).collect());
        Self { layout, keys: keys.unwrap_or_default() }
    }

    /// Whether this layout was made here, and is not the user's.
    pub fn is_own(layout: &str) -> bool {
        layout.contains(OWN)
    }

    /// Whether the layout in use is no longer the user's own.
    pub fn are_used(&self) -> bool {
        self.keys.iter().any(|key| key.gives.is_some())
    }

    /// The user's own layout.
    pub fn layout(&self) -> &str {
        &self.layout
    }

    /// Whether there is a key for `c`. Chromium cuts the number of a character to 16 bits and types another
    /// one for an emoji, so those have none.
    pub fn can_give(&self, c: char) -> bool {
        !self.keys.is_empty() && !c.is_control() && c.len_utf16() == 1 && symbol_of(c).is_some()
    }

    /// Puts `c` on a key, in place of the character that has been there longest. The others stay, since a
    /// program may look up an earlier key press only now. `None` if there is no key or no symbol for it.
    pub fn give(&mut self, c: char) -> Option<Given> {
        let symbol = symbol_of(c)?;
        if let Some(there) = self.keys.iter().find(|key| key.gives == Some(symbol)) {
            return Some(Given { key: there.code, layout: None });
        }
        let mut spare = self.keys.pop_front()?;
        spare.gives = Some(symbol);
        let key = spare.code;
        self.keys.push_back(spare);
        Some(Given { key, layout: Some(self.extended()?) })
    }

    /// The user's layout with what the spare keys give.
    fn extended(&self) -> Option<String> {
        let (before, symbols) = self.layout.split_at(self.layout.find("xkb_symbols")?);
        let (_, symbols) = symbols.split_once('{')?;
        // The parts of a key end in the same way, but not at the beginning of a line.
        let (symbols, after) = symbols.split_at(symbols.find("\n};")?);
        let line = |key: &Spare| Some(format!("\nkey <{}> {{ [ {:#x} ] }};", key.name, key.gives?.raw()));
        let given: String = self.keys.iter().filter_map(line).collect();
        Some(format!("{before}{OWN} {{{symbols}{given}{after}"))
    }
}

impl Spare {
    /// `None` if the key types something in one of the layouts.
    fn on(map: &Keymap, code: u32) -> Option<Self> {
        let key = Keycode::new(code + EVDEV_OFFSET);
        let name = map.key_get_name(key)?.to_owned();
        let mut levels = (0..map.num_layouts_for_key(key))
            .flat_map(|layout| (0..map.num_levels_for_key(key, layout)).map(move |level| (layout, level)));
        let types = |symbol: &Keysym| keysym_to_utf32(*symbol) != 0;
        let is_spare = !levels.any(|(layout, level)| map.key_get_syms_by_level(key, layout, level).iter().any(types));
        is_spare.then_some(Self { code, name, gives: None })
    }
}
