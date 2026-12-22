//! Where Cloudglide keeps its files.

use std::env::var_os;
use std::path::PathBuf;

/// The voice models: `CLOUDGLIDE_MODELS_DIR`, or a folder in the user's data.
pub fn models() -> PathBuf {
    from_environment("CLOUDGLIDE_MODELS_DIR").unwrap_or_else(|| data().join("models"))
}

fn data() -> PathBuf {
    from_environment("XDG_DATA_HOME")
        .or_else(|| from_environment("HOME").map(|home| home.join(".local/share")))
        .unwrap_or_default()
        .join("cloudglide")
}

/// Relative paths do not count, as the XDG specification asks.
fn from_environment(name: &str) -> Option<PathBuf> {
    var_os(name).map(PathBuf::from).filter(|path| path.is_absolute())
}
