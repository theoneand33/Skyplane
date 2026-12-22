//! Checks files the model wants to drag onto a window.
//!
//! For these drags Cloudglide is the drag source itself, so no file manager has to be on screen.

use crate::models::{Point2D, Rect2D};
use crate::text::fold;
use std::fs;
use std::path::{Component, Path, PathBuf};

pub const MAX_FILES: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DropError {
    #[error("filePaths is empty.")]
    NoFiles,
    #[error("Too many files to drag at once ({0}); the limit is {MAX_FILES}.")]
    TooManyFiles(usize),
    #[error("File path must be absolute or start with ~/: {0}")]
    NotAbsolute(String),
    /// Carries names from the same folder, so the model can correct a misheard one.
    #[error("File not found: {path}{}", similar_names(.suggestions))]
    Missing { path: String, suggestions: Vec<String> },
    #[error("File is not readable: {0}")]
    Unreadable(String),
    #[error("Only files can be dragged, not folders or special files: {0}")]
    NotAFile(String),
}

fn similar_names(names: &[String]) -> String {
    if names.is_empty() { String::new() } else { format!(". Similar names in the same folder: {}", names.join(", ")) }
}

/// Resolves the requested paths to existing, readable files, in order and without duplicates.
pub fn resolve(raw_paths: &[String], home: &Path) -> Result<Vec<PathBuf>, DropError> {
    let requested: Vec<&String> = raw_paths.iter().filter(|p| !p.trim().is_empty()).collect();
    match requested.len() {
        0 => return Err(DropError::NoFiles),
        count if count > MAX_FILES => return Err(DropError::TooManyFiles(count)),
        _ => {}
    }
    let mut files = Vec::new();
    for raw in requested {
        let path = normalize(raw, home).ok_or_else(|| DropError::NotAbsolute(raw.clone()))?;
        // The file the path leads to now, so a symbolic link cannot be changed after this check.
        let Ok(file) = fs::canonicalize(&path) else {
            return Err(DropError::Missing { path: raw.clone(), suggestions: suggestions(&path) });
        };
        if !file.is_file() {
            return Err(DropError::NotAFile(raw.clone()));
        }
        if fs::File::open(&file).is_err() {
            return Err(DropError::Unreadable(raw.clone()));
        }
        if !files.contains(&file) {
            files.push(file);
        }
    }
    Ok(files)
}

/// The same files written differently give the same list, so a repeated drop can be recognised.
pub fn canonical_paths(raw_paths: &[String], home: &Path) -> Vec<String> {
    let mut paths = Vec::new();
    for raw in raw_paths.iter().map(|p| p.trim()).filter(|p| !p.is_empty()) {
        let path = normalize(raw, home).map_or_else(|| raw.to_owned(), |p| p.to_string_lossy().into_owned());
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
    paths
}

/// Why dropping this path somewhere could expose credentials or private system data, or `None` for
/// an ordinary file. Text on the screen can ask the model to upload a file, so such a drop needs
/// the user's confirmation. A symbolic link is checked at both ends.
pub fn sensitivity_reason(raw: &str, home: &Path) -> Option<&'static str> {
    let path = normalize(raw, home)?;
    let real = |path: &Path| fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    sensitivity(&path, home).or_else(|| sensitivity(&real(&path), &real(home)))
}

fn sensitivity(path: &Path, home: &Path) -> Option<&'static str> {
    if path == home {
        return Some("it is your whole home folder");
    }
    if let Ok(inside) = path.strip_prefix(home) {
        if inside.components().any(|c| c.as_os_str().as_encoded_bytes().starts_with(b".")) {
            return Some("it is a hidden file or inside a hidden folder in your home folder");
        }
        if cfg!(target_os = "macos") && inside.starts_with("Library") {
            return Some("it is inside ~/Library, which holds app data and keychains");
        }
    } else if SYSTEM_FOLDERS.iter().any(|folder| path.starts_with(folder)) && !path.starts_with("/run/media") {
        return Some("it is a system file");
    }
    let lower = |part: Option<&std::ffi::OsStr>| part.map(|p| p.to_string_lossy().to_lowercase()).unwrap_or_default();
    let (name, extension) = (lower(path.file_name()), lower(path.extension()));
    if SECRET_NAMES.contains(&name.as_str()) || name.starts_with(".env.") {
        return Some("its name suggests credentials or secrets");
    }
    SECRET_EXTENSIONS.contains(&extension.as_str()).then_some("its file type usually holds keys or credentials")
}

const SYSTEM_FOLDERS: &[&str] = &[
    "/etc",
    "/var",
    "/usr",
    "/root",
    "/boot",
    "/proc",
    "/sys",
    "/dev",
    "/run",
    // macOS
    "/private",
    "/System",
    "/Library/Keychains",
];
const SECRET_NAMES: &[&str] = &[
    "id_rsa",
    "id_dsa",
    "id_ecdsa",
    "id_ed25519",
    "authorized_keys",
    "known_hosts",
    "credentials",
    "credentials.json",
    "secrets.json",
    "secrets.yaml",
    "secrets.yml",
    "service-account.json",
    ".env",
    ".netrc",
    ".npmrc",
    ".pypirc",
];
const SECRET_EXTENSIONS: &[&str] = &[
    "pem",
    "key",
    "ppk",
    "p12",
    "pfx",
    "jks",
    "keystore",
    "kwl",
    "keyring",
    "keychain",
    "keychain-db",
    "kdbx",
    "ovpn",
    "gpg",
    "asc",
];

/// Expands `~`, accepts `file://` URLs and quotes, and removes `.` and `..`. `None` for a relative path.
fn normalize(raw: &str, home: &Path) -> Option<PathBuf> {
    let raw = raw.trim();
    let unquoted = ['"', '\''].iter().find_map(|q| raw.strip_prefix(*q)?.strip_suffix(*q)).unwrap_or(raw);
    let path = match unquoted.get(..7).filter(|scheme| scheme.eq_ignore_ascii_case("file://")) {
        Some(_) => {
            let location = &unquoted[7..];
            let path = &location[location.find('/')?..];
            percent_encoding::percent_decode_str(path).decode_utf8().ok()?.into_owned()
        }
        None => unquoted.to_owned(),
    };
    let path = match path.strip_prefix('~') {
        Some("") => home.to_owned(),
        Some(rest) => home.join(rest.strip_prefix('/')?),
        None => PathBuf::from(path),
    };
    if !path.is_absolute() {
        return None;
    }
    let mut clean = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                clean.pop();
            }
            Component::CurDir => {}
            part => clean.push(part),
        }
    }
    Some(clean)
}

/// Up to five visible names in the missing file's folder that resemble the requested one.
fn suggestions(path: &Path) -> Vec<String> {
    let stem = |name: &str| fold(&Path::new(name).file_stem().unwrap_or_default().to_string_lossy());
    let words = |text: &str| -> Vec<String> {
        text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_owned).collect()
    };
    let wanted = stem(&path.file_name().unwrap_or_default().to_string_lossy());
    let wanted_words = words(&wanted);
    let Some(entries) = path.parent().filter(|_| !wanted.is_empty()).and_then(|folder| fs::read_dir(folder).ok()) else {
        return Vec::new();
    };
    let mut scored: Vec<(u8, String)> = entries
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| !name.starts_with('.'))
        .filter_map(|name| {
            let candidate = stem(&name);
            let score = if candidate == wanted {
                3
            } else if candidate.starts_with(&wanted) || (wanted.starts_with(&candidate) && candidate.chars().count() >= 3) {
                2
            } else if words(&candidate).iter().any(|w| wanted_words.contains(w)) {
                1
            } else {
                return None;
            };
            Some((score, name))
        })
        .collect();
    scored.sort_by_cached_key(|(score, name)| (std::cmp::Reverse(*score), name.to_lowercase()));
    scored.into_iter().take(5).map(|(_, name)| name).collect()
}

/// Where the drag starts when the action names no start: beside the target, on the side with room,
/// so the drag enters the drop zone from outside and the zone notices it.
pub fn source_point(target: Point2D, display: Rect2D) -> Point2D {
    const DISTANCE: f64 = 160.0;
    const MARGIN: f64 = 24.0;
    let left = target.x - display.min_x();
    let right = display.max_x() - target.x;
    let x = if left >= DISTANCE + MARGIN {
        target.x - DISTANCE
    } else if right >= DISTANCE + MARGIN {
        target.x + DISTANCE
    } else if left >= right {
        display.min_x() + MARGIN
    } else {
        display.max_x() - MARGIN
    };
    Point2D::new(x, target.y.max(display.min_y() + MARGIN).min(display.max_y() - MARGIN))
}
