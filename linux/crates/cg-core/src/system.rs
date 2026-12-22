//! What the system Cloudglide runs on is called, for the user and for the model.

pub const NAME: &str = if cfg!(target_os = "macos") { "macOS" } else { "Linux" };
/// Where API keys are kept.
pub const KEYRING: &str = if cfg!(target_os = "macos") { "keychain" } else { "keyring" };
