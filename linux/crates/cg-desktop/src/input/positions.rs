//! Where the keys of a shortcut are on the keyboard, by the numbers of the Linux input system.

/// The keys that type a character on a US keyboard, row by row. Each row begins at this number.
const ROWS: [(u32, &str); 4] = [(2, "1234567890-="), (16, "qwertyuiop[]"), (30, "asdfghjkl;'`"), (43, "\\zxcvbnm,./")];

const NAMED: [(&str, u32); 27] = [
    ("escape", 1),
    ("backspace", 14),
    ("tab", 15),
    ("return", 28),
    ("space", 57),
    ("f1", 59),
    ("f2", 60),
    ("f3", 61),
    ("f4", 62),
    ("f5", 63),
    ("f6", 64),
    ("f7", 65),
    ("f8", 66),
    ("f9", 67),
    ("f10", 68),
    ("f11", 87),
    ("f12", 88),
    ("home", 102),
    ("up", 103),
    ("pageup", 104),
    ("left", 105),
    ("right", 106),
    ("end", 107),
    ("down", 108),
    ("pagedown", 109),
    ("insert", 110),
    ("delete", 111),
];

/// The place of a [`KeyChord`](cg_core::key_chord::KeyChord) key.
pub fn code(key: &str) -> Option<u32> {
    let named = NAMED.iter().find(|(name, _)| *name == key).map(|(_, code)| *code);
    named.or_else(|| ROWS.iter().find_map(|(first, row)| (key.len() == 1).then(|| row.find(key))?.map(|at| first + at as u32)))
}
