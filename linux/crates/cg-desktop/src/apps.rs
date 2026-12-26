//! Finds installed applications by the name a person says, and starts them.

#[cfg(target_os = "macos")]
mod bundle;
#[cfg(target_os = "linux")]
mod desktop_entry;
mod system;

pub use system::{Programs, StartError, System};

use cg_core::ports::Installed;
use cg_core::safety::apps::{AppClass, classify};
use cg_core::text::{Pattern, contains_term, fold, fold_words};
use cg_core::vocabulary::sounds_like;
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
    (&["brave"], &["brave browser"]),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Application {
    /// What the system calls it: the name of its `.desktop` file without the ending, such as
    /// `org.kde.dolphin`, or on macOS the identifier of its bundle, such as `com.apple.Safari`, or its id in the
    /// Start menu of Windows, such as `Microsoft.Windows.Explorer`.
    pub id: String,
    /// The name in the user's language, then the plain one if it differs.
    pub names: Vec<String>,
    /// The program and its arguments.
    pub command: Vec<String>,
    /// The class of its windows when that is not the id.
    pub window_class: Option<String>,
}

impl Application {
    pub fn name(&self) -> &str {
        &self.names[0]
    }

    /// Whether a window with this application id belongs to it.
    pub fn owns(&self, window_app_id: &str) -> bool {
        let is = |id: &str| id.eq_ignore_ascii_case(window_app_id);
        is(&self.id) || self.window_class.as_deref().is_some_and(is)
    }
}

/// The installed applications. Those that hold secrets are left out.
#[derive(Debug, Default)]
pub struct AppIndex {
    apps: Vec<Application>,
}

impl AppIndex {
    pub fn new(installed: impl IntoIterator<Item = Application>) -> Self {
        let allowed = |app: &Application| app.names.iter().all(|name| classify(&app.id, name) != AppClass::Credentials);
        Self { apps: installed.into_iter().filter(allowed).collect() }
    }

    /// The application meant by `spoken`, or `None` when no or several applications fit.
    pub fn find(&self, spoken: &str) -> Option<&Application> {
        // The full name first, since an article or "app" can be part of it.
        let full = folded_name(spoken)?;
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

    /// What `spoken` means, for opening it without asking the model. Stricter than [`Self::find`]: a part of
    /// a name is not enough, because "the document" is not the Document Viewer.
    pub fn installed(&self, spoken: &str) -> Installed {
        let Some(full) = folded_name(spoken) else { return Installed::Unclear };
        // An article alone stays: "the calendar" can be a part of the window in front.
        let bare = WRAPPER.strip(&full).into_owned();
        let aliases = ALIASES.iter().find(|(said, _)| said.contains(&bare.as_str())).map_or(&[][..], |(_, names)| names);
        let names = [full.as_str(), bare.as_str()].into_iter().chain(aliases.iter().copied());
        let called = names.map(|name| self.named(name)).find(|found| !found.is_empty());
        let found = called.unwrap_or_else(|| {
            let channel = self.matching(|name| is_without_channel(name, &bare));
            if channel.is_empty() { self.matching(|name| is_browser(name, &bare)) } else { channel }
        });
        // "Fire fox" can only be Firefox, unless it is a part of another name.
        let is_part = found.is_empty() && !self.matching(|name| holds_words(name, &bare) || begins(name, &bare)).is_empty();
        let found = if found.is_empty() && !is_part { self.matching(|name| sounds_like(&bare, plain(name))) } else { found };
        match found[..] {
            // Two applications can share the name in one of their languages.
            [app] if self.find(app.name()) == Some(app) => Installed::One(app.name().to_owned()),
            [] if !is_part => Installed::None,
            _ => Installed::Unclear,
        }
    }

    /// The only application whose name has `meant` as a part.
    fn resembling(&self, meant: &str) -> Option<&Application> {
        if fold_words(meant).chars().count() < 2 {
            return None;
        }
        // "T3 Code" for "T3 Code (Nightly)", then "Writer" for "LibreOffice Writer", then "Libre".
        only(&self.matching(|name| is_without_channel(name, meant))).or_else(|| {
            let found = self.matching(|name| holds_words(name, meant));
            only(&if found.is_empty() { self.matching(|name| begins(name, meant)) } else { found })
        })
    }

    pub fn all(&self) -> &[Application] {
        &self.apps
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

/// `spoken` folded, if it can be a name and is no path.
fn folded_name(spoken: &str) -> Option<String> {
    let name = spoken.trim();
    let is_name = !name.is_empty()
        && name.chars().count() <= 128
        && !name.contains("..")
        && !name.chars().any(|c| c.is_control() || "/\\:".contains(c));
    is_name.then(|| fold(name))
}

fn is_without_channel(name: &str, meant: &str) -> bool {
    fold(name).split_once('(').is_some_and(|(before, _)| before.trim() == meant)
}

const BROWSER_KINDS: [&str; 2] = [" web browser", " esr"];

/// Whether `name` is `meant` and what kind of browser that is: "Firefox Web Browser", "Firefox ESR".
fn is_browser(name: &str, meant: &str) -> bool {
    let name = fold(name);
    BROWSER_KINDS.iter().any(|kind| name.strip_suffix(kind) == Some(meant))
}

/// `name` without its channel and the kind of browser, which nobody says.
fn plain(name: &str) -> &str {
    let name = name.split_once('(').map_or(name, |(before, _)| before.trim());
    let end = |kind: &str| {
        name.len().checked_sub(kind.len()).filter(|at| name.get(*at..).is_some_and(|end| end.eq_ignore_ascii_case(kind)))
    };
    BROWSER_KINDS.iter().find_map(|kind| end(kind)).map_or(name, |at| &name[..at])
}

fn holds_words(name: &str, meant: &str) -> bool {
    contains_term(&fold_words(name), &[&fold_words(meant)])
}

fn begins(name: &str, meant: &str) -> bool {
    let words = fold_words(meant);
    words.chars().count() >= 4 && fold_words(name).starts_with(&words)
}

fn only<'a>(found: &[&'a Application]) -> Option<&'a Application> {
    if let [app] = found { Some(app) } else { None }
}
