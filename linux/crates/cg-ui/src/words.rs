//! What the interface says about the system it runs on.

pub use system::{HOW_IT_ASKS, IN_THE_KEYRING, NO_SHORTCUTS, who_asks};

#[cfg(target_os = "linux")]
mod system {
    pub const HOW_IT_ASKS: &str = "The desktop asks what you want to share.";
    pub const IN_THE_KEYRING: &str = "In the keyring";
    pub const NO_SHORTCUTS: &str = "The desktop granted none. Its own settings can bind a key to “skyplane-desktop press voice”, “press composer”, “press stop” or “press repeat”.";

    /// Who asks the user before anything is shared.
    pub fn who_asks(model: &str) -> String {
        format!("The desktop asks before {model} can see the screen or use the mouse and keyboard.")
    }
}

#[cfg(target_os = "macos")]
mod system {
    pub const HOW_IT_ASKS: &str = "macOS asks for your permission the first time.";
    pub const IN_THE_KEYRING: &str = "In the keychain";
    pub const NO_SHORTCUTS: &str = "macOS granted none. Another application may be using them.";

    pub fn who_asks(model: &str) -> String {
        format!("macOS asks before {model} can see the screen or use the mouse and keyboard.")
    }
}

#[cfg(target_os = "windows")]
mod system {
    pub const HOW_IT_ASKS: &str = "Windows does not ask you about it.";
    pub const IN_THE_KEYRING: &str = "In Credential Manager";
    pub const NO_SHORTCUTS: &str = "Windows granted none. Another application may be using them.";

    pub fn who_asks(model: &str) -> String {
        format!(
            "{model} sees the screen and uses the mouse and keyboard once you talk or send an instruction. Windows does not ask."
        )
    }
}
