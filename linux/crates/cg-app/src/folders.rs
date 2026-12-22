//! Where Cloudglide keeps its files.

use std::env::var_os;
use std::path::PathBuf;

/// As earlier versions for macOS wrote it, which matters on some disks.
const MODELS: &str = if cfg!(target_os = "macos") { "Models" } else { "models" };

/// The voice models: `CLOUDGLIDE_MODELS_DIR`, or a folder in the user's data.
pub fn models() -> PathBuf {
    from_environment("CLOUDGLIDE_MODELS_DIR").unwrap_or_else(|| own_data().join(MODELS))
}

pub fn memory() -> PathBuf {
    own_data().join("memory.sqlite3")
}

pub fn settings() -> PathBuf {
    own_settings().join("settings.json")
}

pub fn home() -> PathBuf {
    from_environment("HOME").unwrap_or_default()
}

/// Earlier versions for macOS kept the memory and the voice models here too.
#[cfg(target_os = "macos")]
fn own_data() -> PathBuf {
    home().join("Library/Application Support/Cloudglide")
}

#[cfg(target_os = "macos")]
fn own_settings() -> PathBuf {
    own_data()
}

/// The user's data of all applications.
#[cfg(target_os = "linux")]
pub fn data() -> PathBuf {
    user_folder("XDG_DATA_HOME", ".local/share")
}

#[cfg(target_os = "linux")]
fn own_data() -> PathBuf {
    data().join("cloudglide")
}

#[cfg(target_os = "linux")]
fn own_settings() -> PathBuf {
    user_folder("XDG_CONFIG_HOME", ".config").join("cloudglide")
}

#[cfg(target_os = "linux")]
fn user_folder(variable: &str, in_home: &str) -> PathBuf {
    from_environment(variable).unwrap_or_else(|| home().join(in_home))
}

/// Relative paths do not count, as the XDG specification asks.
fn from_environment(name: &str) -> Option<PathBuf> {
    var_os(name).map(PathBuf::from).filter(|path| path.is_absolute())
}
