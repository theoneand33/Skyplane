//! Reads key names the way models write them: `ArrowDown`, `up_arrow`, `ctrl+shift+g`.

use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Modifier {
    Ctrl,
    Shift,
    /// Option on a Mac.
    Alt,
    /// Command on a Mac, the Windows key on a PC.
    Meta,
}

impl Modifier {
    /// What applications use for their own shortcuts, such as Copy: Command on a Mac and Ctrl elsewhere.
    /// "cmd" means this one, since models often write macOS shortcuts.
    pub const MAIN: Self = if cfg!(target_os = "macos") { Self::Meta } else { Self::Ctrl };
    /// How to write it in an action.
    pub const MAIN_NAME: &str = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };

    /// How to write it in an action, for [`Self::parse`] to read on every system.
    pub fn name(self) -> &'static str {
        match self {
            Self::Ctrl => "ctrl",
            Self::Shift => "shift",
            Self::Alt => "alt",
            Self::Meta => "meta",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Some(match name.trim().to_lowercase().as_str() {
            "ctrl" | "control" => Self::Ctrl,
            "cmd" | "command" => Self::MAIN,
            "shift" => Self::Shift,
            "alt" | "opt" | "option" => Self::Alt,
            "meta" | "super" | "win" | "windows" => Self::Meta,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyChord {
    /// One lower-case character, or a name such as `return`, `pageup` or `f5`.
    pub key: String,
    pub modifiers: BTreeSet<Modifier>,
}

impl KeyChord {
    /// `None` when the key or a modifier is unknown.
    pub fn parse(key: &str, modifiers: &[String]) -> Option<Self> {
        let mut held = modifiers.iter().map(|m| Modifier::parse(m)).collect::<Option<BTreeSet<_>>>()?;
        let mut key = key;
        // Leading modifiers belong to the chord; a "+" that is left is the plus key itself.
        while let Some((first, rest)) = key.split_once('+')
            && let Some(modifier) = Modifier::parse(first)
            && !rest.is_empty()
        {
            held.insert(modifier);
            key = rest;
        }
        Some(Self { key: key_name(key)?, modifiers: held })
    }
}

/// As [`KeyChord::parse`] reads it.
impl std::fmt::Display for KeyChord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.modifiers.iter().try_for_each(|held| write!(f, "{}+", held.name()))?;
        f.write_str(&self.key)
    }
}

fn key_name(raw: &str) -> Option<String> {
    if raw == " " {
        return Some("space".into());
    }
    let raw = raw.trim().to_lowercase();
    let mut chars = raw.chars();
    if let (Some(only), None) = (chars.next(), chars.next()) {
        return (!only.is_control()).then_some(raw);
    }
    let name = match raw.replace(['-', '_', ' '], "").as_str() {
        "return" | "enter" | "kpenter" => "return",
        "tab" => "tab",
        "space" | "spacebar" => "space",
        "backspace" | "back" => "backspace",
        "delete" | "del" | "forwarddelete" | "fwddelete" => "delete",
        "insert" | "ins" => "insert",
        "escape" | "esc" => "escape",
        "left" | "arrowleft" | "leftarrow" => "left",
        "right" | "arrowright" | "rightarrow" => "right",
        "up" | "arrowup" | "uparrow" => "up",
        "down" | "arrowdown" | "downarrow" => "down",
        "home" => "home",
        "end" => "end",
        "pageup" | "pgup" => "pageup",
        "pagedown" | "pgdn" | "pgdown" => "pagedown",
        "plus" => "+",
        "equal" | "equals" => "=",
        "minus" | "dash" => "-",
        "bracketleft" => "[",
        "bracketright" => "]",
        "quote" => "'",
        "semicolon" => ";",
        "backslash" => "\\",
        "comma" => ",",
        "slash" => "/",
        "period" | "dot" => ".",
        "grave" | "backquote" => "`",
        "tilde" => "~",
        name => {
            let number: u8 = name.strip_prefix('f')?.parse().ok()?;
            return (1..=12).contains(&number).then(|| format!("f{number}"));
        }
    };
    Some(name.into())
}
