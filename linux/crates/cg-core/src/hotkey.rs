//! Skyplane's global shortcuts.

/// The keys to ask for, such as "ctrl+space". A letter stands for the place it has on a US keyboard. Nothing is
/// asked for while the user chooses other keys.
pub type Wanted = Vec<(Hotkey, String)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Hotkey {
    /// Starts and stops listening, or listens while it is held.
    Voice,
    /// Opens and closes the text field.
    Composer,
    /// Stops everything at once.
    Stop,
    /// Carries out the last instruction again.
    Repeat,
}

impl Hotkey {
    pub const ALL: [Self; 4] = [Self::Voice, Self::Composer, Self::Stop, Self::Repeat];

    pub fn id(self) -> &'static str {
        match self {
            Self::Voice => "voice",
            Self::Composer => "composer",
            Self::Stop => "stop",
            Self::Repeat => "repeat",
        }
    }

    /// The keys until the user chooses others.
    pub fn default_keys(self) -> &'static str {
        match self {
            Self::Voice => "ctrl+space",
            Self::Composer if cfg!(target_os = "macos") => "shift+super+j",
            Self::Composer => "ctrl+shift+j",
            Self::Stop => "ctrl+alt+space",
            Self::Repeat => "ctrl+alt+r",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|key| key.id() == id)
    }
}
