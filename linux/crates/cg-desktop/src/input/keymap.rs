//! Finds the keys that give a character or name on the user's keyboard layout.

use cg_core::key_chord::{KeyChord, Modifier};
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::os::fd::AsRawFd;
use xkbcommon::xkb::{self, Keycode, Keysym, keysyms};

/// Key codes of the Linux input system are this much lower than those of XKB.
pub(super) const EVDEV_OFFSET: u32 = 8;
/// X11 programs, which run through XWayland, get no keys above this.
const LAST_X11_CODE: u32 = 255;

/// A keyboard layout as a table from symbols to keys.
#[derive(Debug, Default)]
pub struct Keymap {
    /// For each layout group: the key with a symbol, and the modifier keys that symbol needs.
    groups: Vec<HashMap<Keysym, (u32, Vec<u32>)>>,
    /// The modifiers, as XKB's mask, that each of the modifier keys holds.
    modifiers: HashMap<u32, u32>,
}

impl Keymap {
    /// The text of a keymap that a compositor shares as a file.
    pub fn read_text(file: &impl AsRawFd, size: u32) -> Option<String> {
        let mut text = Vec::new();
        // The compositor may share one file among its clients, so its position is not ours to trust.
        let mut file = File::open(format!("/proc/self/fd/{}", file.as_raw_fd())).ok()?;
        file.by_ref().take(size.into()).read_to_end(&mut text).ok()?;
        while text.last() == Some(&0) {
            text.pop();
        }
        String::from_utf8(text).ok()
    }

    /// The layout that `XKB_DEFAULT_LAYOUT` names, or a US one.
    pub fn default_text() -> Option<String> {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let map = xkb::Keymap::new_from_names(&context, "", "", "", "", None, xkb::KEYMAP_COMPILE_NO_FLAGS)?;
        Some(map.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1))
    }

    /// Reads a keymap in XKB's text format, as compositors send it.
    pub fn parse(text: String) -> Option<Self> {
        Some(Self::read(&compile(text)?))
    }

    /// What each key gives without modifiers, in the first layout of a keymap in XKB's text format.
    pub fn plain_symbols(text: String) -> Option<HashMap<u32, Keysym>> {
        let map = compile(text)?;
        let codes = map.min_keycode().raw().max(EVDEV_OFFSET)..=map.max_keycode().raw();
        let plain = |code: u32| match map.key_get_syms_by_level(Keycode::new(code), 0, 0) {
            [symbol] => Some((code - EVDEV_OFFSET, *symbol)),
            _ => None,
        };
        Some(codes.filter_map(plain).collect())
    }

    pub fn read(map: &xkb::Keymap) -> Self {
        let (first, last) = (map.min_keycode().raw().max(EVDEV_OFFSET), map.max_keycode().raw().min(LAST_X11_CODE));
        let codes = || (first..=last).map(Keycode::new);
        let plain = |symbol| codes().find(|code| map.key_get_syms_by_level(*code, 0, 0) == [Keysym::new(symbol)]);
        // Only Shift and AltGr choose a level without doing something else.
        let shifts: Vec<(u32, u32)> = [(xkb::MOD_NAME_SHIFT, keysyms::KEY_Shift_L), ("Mod5", keysyms::KEY_ISO_Level3_Shift)]
            .into_iter()
            .filter_map(|(name, symbol)| {
                let index = map.mod_get_index(name);
                Some(((index != xkb::MOD_INVALID).then(|| 1 << index)?, plain(symbol)?.raw() - EVDEV_OFFSET))
            })
            .collect();
        let held_for = |mut mask: u32| {
            let mut keys = Vec::new();
            for (modifier, key) in &shifts {
                if mask & modifier != 0 {
                    mask &= !modifier;
                    keys.push(*key);
                }
            }
            (mask == 0).then_some(keys)
        };

        let mut groups = vec![HashMap::new(); map.num_layouts() as usize];
        for (group, symbols) in (0..).zip(&mut groups) {
            for code in codes().filter(|code| map.num_layouts_for_key(*code) > 0) {
                // Keys with fewer layouts, such as Return, wrap around.
                let layout = group % map.num_layouts_for_key(code);
                for level in 0..map.num_levels_for_key(code, layout) {
                    let [symbol] = map.key_get_syms_by_level(code, layout, level) else { continue };
                    let mut masks = [0; 16];
                    let count = map.key_get_mods_for_level(code, layout, level, &mut masks);
                    let Some(held) = masks[..count].iter().filter_map(|mask| held_for(*mask)).min_by_key(Vec::len) else {
                        continue;
                    };
                    let better = symbols.get(symbol).is_none_or(|(_, now): &(u32, Vec<u32>)| held.len() < now.len());
                    if better {
                        symbols.insert(*symbol, (code.raw() - EVDEV_OFFSET, held));
                    }
                }
            }
        }
        let mut state = xkb::State::new(map);
        let mut held_by = |code| {
            state.update_key(code, xkb::KeyDirection::Down);
            let mask = state.serialize_mods(xkb::STATE_MODS_DEPRESSED);
            state.update_key(code, xkb::KeyDirection::Up);
            (code.raw() - EVDEV_OFFSET, mask)
        };
        let modifiers = codes().map(&mut held_by).filter(|(_, mask)| *mask != 0).collect();
        Self { groups, modifiers }
    }

    /// The modifiers, as XKB's mask, that `key` holds. Zero for other keys.
    pub fn modifier(&self, key: u32) -> u32 {
        self.modifiers.get(&key).copied().unwrap_or_default()
    }

    /// The keys to hold for `chord` in this layout group, modifiers first.
    pub fn keys(&self, chord: &KeyChord, group: u32) -> Option<Vec<u32>> {
        let symbols = self.groups.get(group as usize)?;
        let (key, shifts) = symbols.get(&symbol(&chord.key)?)?;
        let mut keys = Vec::new();
        for modifier in &chord.modifiers {
            let symbol = match modifier {
                Modifier::Ctrl => keysyms::KEY_Control_L,
                Modifier::Shift => keysyms::KEY_Shift_L,
                Modifier::Alt => keysyms::KEY_Alt_L,
                Modifier::Meta => keysyms::KEY_Super_L,
            };
            keys.push(symbols.get(&Keysym::new(symbol))?.0);
        }
        for shift in shifts {
            if !keys.contains(shift) {
                keys.push(*shift);
            }
        }
        keys.push(*key);
        Some(keys)
    }
}

pub(super) fn compile(text: String) -> Option<xkb::Keymap> {
    let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    xkb::Keymap::new_from_string(&context, text, xkb::KEYMAP_FORMAT_TEXT_V1, xkb::KEYMAP_COMPILE_NO_FLAGS)
}

pub(super) fn symbol_of(c: char) -> Option<Keysym> {
    let symbol = xkb::utf32_to_keysym(c.into());
    (symbol.raw() != keysyms::KEY_NoSymbol).then_some(symbol)
}

/// The symbol for a [`KeyChord`] key: one character or a name.
fn symbol(key: &str) -> Option<Keysym> {
    let mut chars = key.chars();
    if let (Some(only), None) = (chars.next(), chars.next()) {
        return symbol_of(only);
    }
    Some(Keysym::new(match key {
        "return" => keysyms::KEY_Return,
        "tab" => keysyms::KEY_Tab,
        "space" => keysyms::KEY_space,
        "backspace" => keysyms::KEY_BackSpace,
        "delete" => keysyms::KEY_Delete,
        "insert" => keysyms::KEY_Insert,
        "escape" => keysyms::KEY_Escape,
        "left" => keysyms::KEY_Left,
        "right" => keysyms::KEY_Right,
        "up" => keysyms::KEY_Up,
        "down" => keysyms::KEY_Down,
        "home" => keysyms::KEY_Home,
        "end" => keysyms::KEY_End,
        "pageup" => keysyms::KEY_Prior,
        "pagedown" => keysyms::KEY_Next,
        name => keysyms::KEY_F1 + name.strip_prefix('f')?.parse::<u32>().ok()?.checked_sub(1)?,
    }))
}
