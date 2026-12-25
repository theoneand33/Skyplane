//! Where Skyplane keeps its files.

use std::env::{home_dir, var_os};
use std::path::PathBuf;

const MODELS: &str = if cfg!(target_os = "linux") { "models" } else { "Models" };

/// The voice models: `SKYPLANE_DESKTOP_MODELS_DIR`, or a folder in the user's data.
pub fn models() -> PathBuf {
    from_environment("SKYPLANE_DESKTOP_MODELS_DIR").unwrap_or_else(|| own_data().join(MODELS))
}

pub fn memory() -> PathBuf {
    own_data().join("memory.sqlite3")
}

/// New versions that were downloaded.
pub fn updates() -> PathBuf {
    own_data().join("updates")
}

pub fn settings() -> PathBuf {
    own_settings().join("settings.json")
}

pub fn home() -> PathBuf {
    home_dir().filter(|path| path.is_absolute()).unwrap_or_default()
}

#[cfg(target_os = "macos")]
fn own_data() -> PathBuf {
    home().join("Library/Application Support/Skyplane")
}

/// Not the folder that follows the user to other computers: the models are large.
#[cfg(target_os = "windows")]
fn own_data() -> PathBuf {
    from_environment("LOCALAPPDATA").unwrap_or_else(|| home().join(r"AppData\Local")).join("Skyplane")
}

#[cfg(not(target_os = "linux"))]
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
    data().join("skyplane-desktop")
}

#[cfg(target_os = "linux")]
fn own_settings() -> PathBuf {
    user_folder("XDG_CONFIG_HOME", ".config").join("skyplane-desktop")
}

#[cfg(target_os = "linux")]
fn user_folder(variable: &str, in_home: &str) -> PathBuf {
    from_environment(variable).unwrap_or_else(|| home().join(in_home))
}

/// Relative paths do not count, as the XDG specification asks.
fn from_environment(name: &str) -> Option<PathBuf> {
    var_os(name).map(PathBuf::from).filter(|path| path.is_absolute())
}
