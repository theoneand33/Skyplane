//! What the system Skyplane runs on is called, for the user and for the model.

/// The system's name, and the user's words for the place where it keeps API keys.
const WORDS: (&str, &str) = if cfg!(target_os = "macos") {
    ("macOS", "keychain")
} else if cfg!(windows) {
    ("Windows", "Credential Manager")
} else {
    ("Linux", "keyring")
};

pub const NAME: &str = WORDS.0;
/// Where API keys are kept.
pub const KEYRING: &str = WORDS.1;
