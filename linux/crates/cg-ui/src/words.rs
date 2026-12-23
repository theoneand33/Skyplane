//! What the interface says about the system it runs on.

/// Who asks the user before anything is shared.
pub const ASKER: &str = if cfg!(target_os = "macos") { "macOS" } else { "The desktop" };
pub const HOW_IT_ASKS: &str = if cfg!(target_os = "macos") {
    "macOS asks for your permission the first time."
} else {
    "The desktop asks what you want to share."
};
pub const NO_SHORTCUTS: &str = if cfg!(target_os = "macos") {
    "macOS granted none. Another application may be using them."
} else {
    "The desktop granted none. Its own settings can bind a key to “skyplane-desktop press voice”, “press composer” or “press stop”."
};
