//! The user's folder for downloads. It shows how far a download is while its window is covered.

use cg_core::ports::Download;
use std::env::home_dir;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The endings that browsers and download programs give to a file until they have all of it, or to the file
/// beside it that says what is missing.
const UNFINISHED: &[&str] = &["part", "partial", "crdownload", "opdownload", "download", "aria2", "tmp"];

/// Everything in it that could be a download. Nothing if the folder is not there or may not be read.
pub fn read(folder: &Path) -> Vec<Download> {
    let Ok(entries) = std::fs::read_dir(folder) else { return Vec::new() };
    let download = |entry: std::fs::DirEntry| {
        let (path, about) = (entry.path(), entry.metadata().ok()?);
        let ending = path.extension().and_then(|ending| ending.to_str()).unwrap_or_default().to_lowercase();
        let is_partial = UNFINISHED.contains(&ending.as_str());
        // Safari keeps an unfinished download in a folder.
        (about.is_file() || is_partial).then(|| Download {
            name: entry.file_name().to_string_lossy().into_owned(),
            bytes: about.len(),
            changed: about.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            is_partial,
        })
    };
    entries.flatten().filter_map(download).collect()
}

/// Where it is, if the user has a home.
pub fn folder() -> Option<PathBuf> {
    let home = home_dir().filter(|path| path.is_absolute())?;
    #[cfg(target_os = "linux")]
    if let Some(folder) = chosen(&home) {
        return Some(folder);
    }
    Some(home.join("Downloads"))
}

/// The desktops write down where it is, because its name is in the user's language.
#[cfg(target_os = "linux")]
fn chosen(home: &Path) -> Option<PathBuf> {
    let own = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|path| path.is_absolute());
    named_in(&std::fs::read_to_string(own.unwrap_or_else(|| home.join(".config")).join("user-dirs.dirs")).ok()?, home)
}

/// Reads `XDG_DOWNLOAD_DIR="$HOME/Descargas"`. The home itself stands for no folder of its own, and the rest of what is in
/// there is nobody's business.
#[cfg(target_os = "linux")]
pub fn named_in(directories: &str, home: &Path) -> Option<PathBuf> {
    let value = directories.lines().find_map(|line| line.trim().strip_prefix("XDG_DOWNLOAD_DIR="))?.trim().trim_matches('"');
    let folder = match value.strip_prefix("$HOME") {
        Some(within) => home.join(within.trim_start_matches('/')),
        None => PathBuf::from(value),
    };
    (folder.is_absolute() && folder != home).then_some(folder)
}
