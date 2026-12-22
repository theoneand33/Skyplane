//! Finds installed applications by the name a person says, and starts them.

mod entry;
mod system;

pub use entry::Application;
pub use system::{Programs, StartError, System};

use cg_core::safety::apps::{AppClass, classify};
use cg_core::text::{Pattern, fold, fold_words};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// Words around a name: "the app Dolphin", "la aplicación de Dolphin", "die Anwendung Dolphin".
static WRAPPER: LazyLock<Pattern> = LazyLock::new(|| {
    Pattern::new(
        r"^(?:(?:la|el|mi|una?|the|my|an?|le|une|mon|ma|die|der|das|eine?|meine?) |l['’] ?)?(?:app|aplicacion|application|anwendung|aplicativo|applicazione)(?: (?:de|of) | d['’] ?| )",
    )
});
static ARTICLE: LazyLock<Pattern> =
    LazyLock::new(|| Pattern::new(r"^(?:(?:la|el|mi|una?|the|my|an?|le|une|mon|ma|die|der|das|eine?|meine?) |l['’] ?)"));

/// What people and speech recognition say for an application with another name.
const ALIASES: &[(&str, &str)] = &[
    ("vs code", "visual studio code"),
    ("vscode", "visual studio code"),
    ("code", "visual studio code"),
    ("te tres code", "t3 code"),
    ("t tres code", "t3 code"),
    ("t tres", "t3 code"),
    ("te tres", "t3 code"),
    ("t3code", "t3 code"),
    ("ajustes", "system settings"),
    ("configuracion", "system settings"),
    ("preferencias", "system settings"),
    ("settings", "system settings"),
    ("system preferences", "system settings"),
    ("chrome", "google chrome"),
];

/// The applications in the menu. Those that hold secrets are left out.
#[derive(Debug, Default)]
pub struct AppIndex {
    apps: Vec<Application>,
}

impl AppIndex {
    /// Reads the `.desktop` files in `folders`. A file in an earlier folder replaces one with the
    /// same id in a later folder, as the desktop entry specification asks. `locale` is like `es_ES`.
    pub fn read(folders: &[PathBuf], locale: &str) -> Self {
        let mut found = BTreeMap::new();
        for folder in folders {
            for file in desktop_files(folder) {
                let Some(id) = entry_id(folder, &file) else { continue };
                if let std::collections::btree_map::Entry::Vacant(place) = found.entry(id)
                    && let Ok(text) = std::fs::read_to_string(&file)
                {
                    let app = entry::parse(place.key(), &text, locale);
                    place.insert(app);
                }
            }
        }
        let allowed = |app: &Application| app.names.iter().all(|name| classify(&app.id, name) != AppClass::Credentials);
        Self { apps: found.into_values().flatten().filter(allowed).collect() }
    }

    /// The application meant by `spoken`, or `None` when no or several applications fit.
    pub fn find(&self, spoken: &str) -> Option<&Application> {
        let name = spoken.trim();
        let is_name = !name.is_empty()
            && name.chars().count() <= 128
            && !name.contains("..")
            && !name.chars().any(|c| c.is_control() || "/\\:".contains(c));
        if !is_name {
            return None;
        }
        // The full name first, since an article or "app" can be part of it.
        let full = fold(name);
        let bare = WRAPPER.strip(&full).into_owned();
        let bare = ARTICLE.strip(&bare).into_owned();
        for name in [&full, &bare] {
            if self.named(name).next().is_some() {
                return only(self.named(name));
            }
        }
        let meant = ALIASES.iter().find(|(said, _)| *said == bare).map_or(bare.as_str(), |(_, name)| name);
        if let Some(app) = only(self.named(meant)) {
            return Some(app);
        }
        let words = fold_words(meant);
        if words.chars().count() < 2 {
            return None;
        }
        // "T3 Code" for "T3 Code (Nightly)", then "Writer" for "LibreOffice Writer", then "Libre".
        let without_channel = |name: &str| fold(name).split_once('(').is_some_and(|(before, _)| before.trim() == meant);
        let holds_words = |name: &str| format!(" {} ", fold_words(name)).contains(&format!(" {words} "));
        let begins = |name: &str| words.chars().count() >= 4 && fold_words(name).starts_with(&words);
        only(self.matching(without_channel)).or_else(|| {
            if self.matching(holds_words).next().is_some() {
                only(self.matching(holds_words))
            } else {
                only(self.matching(begins))
            }
        })
    }

    pub fn owner(&self, window_app_id: &str) -> Option<&Application> {
        self.apps.iter().find(|app| app.owns(window_app_id))
    }

    fn named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Application> {
        self.matching(move |own| fold(own).trim() == name.trim())
    }

    fn matching<'a>(&'a self, fits: impl Fn(&str) -> bool + 'a) -> impl Iterator<Item = &'a Application> {
        self.apps.iter().filter(move |app| app.names.iter().any(|name| fits(name)))
    }
}

fn only<'a>(mut found: impl Iterator<Item = &'a Application>) -> Option<&'a Application> {
    let first = found.next()?;
    found.next().is_none().then_some(first)
}

/// Every `.desktop` file below `folder`.
fn desktop_files(folder: &Path) -> Vec<PathBuf> {
    let (mut files, mut folders, mut seen) = (Vec::new(), vec![folder.to_owned()], HashSet::new());
    while let Some(folder) = folders.pop() {
        // Links can lead in circles.
        if !folder.canonicalize().is_ok_and(|real| seen.insert(real)) {
            continue;
        }
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|extension| extension == "desktop") {
                files.push(path);
            }
        }
    }
    files
}

/// `kde/okular.desktop` has the id `kde-okular`.
fn entry_id(folder: &Path, file: &Path) -> Option<String> {
    Some(file.strip_prefix(folder).ok()?.with_extension("").to_str()?.replace('/', "-"))
}
