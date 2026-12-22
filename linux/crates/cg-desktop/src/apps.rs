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
const ALIASES: &[(&[&str], &[&str])] = &[
    (&["vs code", "vscode", "code"], &["visual studio code"]),
    (&["te tres code", "t tres code", "t tres", "te tres", "t3code"], &["t3 code"]),
    (
        &["ajustes", "configuracion", "preferencias", "settings", "system settings", "system preferences"],
        // KDE, GNOME, COSMIC and Xfce
        &["system settings", "settings", "cosmic settings", "settings manager"],
    ),
    (&["chrome"], &["google chrome"]),
];

/// The applications in the menu. Those that hold secrets are left out.
#[derive(Debug, Default)]
pub struct AppIndex {
    apps: Vec<Application>,
}

impl AppIndex {
    /// Reads the `.desktop` files in `folders`. A file in an earlier folder replaces one with the
    /// same id in a later folder, as the desktop entry specification asks. `locale` is like `es_ES`,
    /// and `desktops` are the names in `XDG_CURRENT_DESKTOP`.
    pub fn read(folders: &[PathBuf], locale: &str, desktops: &[String]) -> Self {
        let mut found = BTreeMap::new();
        for folder in folders {
            for file in desktop_files(folder) {
                let Some(id) = entry_id(folder, &file) else { continue };
                if let std::collections::btree_map::Entry::Vacant(place) = found.entry(id)
                    && let Ok(text) = std::fs::read_to_string(&file)
                {
                    let app = entry::parse(place.key(), &text, locale, desktops);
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
            let found = self.named(name);
            if !found.is_empty() {
                return only(&found);
            }
        }
        let own = [bare.as_str()];
        let names = ALIASES.iter().find(|(said, _)| said.contains(&bare.as_str())).map_or(&own[..], |(_, names)| names);
        names.iter().find_map(|name| only(&self.named(name))).or_else(|| names.iter().find_map(|name| self.resembling(name)))
    }

    /// The only application whose name has `meant` as a part.
    fn resembling(&self, meant: &str) -> Option<&Application> {
        let words = fold_words(meant);
        if words.chars().count() < 2 {
            return None;
        }
        // "T3 Code" for "T3 Code (Nightly)", then "Writer" for "LibreOffice Writer", then "Libre".
        let without_channel = |name: &str| fold(name).split_once('(').is_some_and(|(before, _)| before.trim() == meant);
        let holds_words = |name: &str| format!(" {} ", fold_words(name)).contains(&format!(" {words} "));
        let begins = |name: &str| words.chars().count() >= 4 && fold_words(name).starts_with(&words);
        only(&self.matching(without_channel)).or_else(|| {
            let found = self.matching(holds_words);
            only(&if found.is_empty() { self.matching(begins) } else { found })
        })
    }

    pub fn owner(&self, window_app_id: &str) -> Option<&Application> {
        self.apps.iter().find(|app| app.owns(window_app_id))
    }

    fn named(&self, name: &str) -> Vec<&Application> {
        self.matching(|own| fold(own).trim() == name.trim())
    }

    fn matching(&self, fits: impl Fn(&str) -> bool) -> Vec<&Application> {
        self.apps.iter().filter(|app| app.names.iter().any(|name| fits(name))).collect()
    }
}

fn only<'a>(found: &[&'a Application]) -> Option<&'a Application> {
    if let [app] = found { Some(app) } else { None }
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
