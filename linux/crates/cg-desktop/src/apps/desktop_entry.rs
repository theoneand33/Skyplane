//! Reads `.desktop` files.

use super::{AppIndex, Application};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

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
                    let app = parse(place.key(), &text, locale, desktops);
                    place.insert(app);
                }
            }
        }
        Self::new(found.into_values().flatten())
    }
}

/// `None` when the file is not an application for the menu of a desktop with the names `desktops`.
fn parse(id: &str, text: &str, locale: &str, desktops: &[String]) -> Option<Application> {
    let group = text.lines().map(str::trim).skip_while(|line| *line != "[Desktop Entry]").skip(1);
    let values: HashMap<&str, &str> = group
        .take_while(|line| !line.starts_with('['))
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.trim_end(), value.trim_start()))
        .collect();
    let is = |key| values.get(key) == Some(&"true");
    let lists = |key, desktop: &str| values.get(key).is_some_and(|listed| listed.split(';').any(|listed| listed == desktop));
    // The first name that a list mentions decides.
    let is_for_desktop = desktops
        .iter()
        .find_map(|desktop| if lists("OnlyShowIn", desktop) { Some(true) } else { lists("NotShowIn", desktop).then_some(false) })
        .unwrap_or(!values.contains_key("OnlyShowIn"));
    if values.get("Type") != Some(&"Application") || is("NoDisplay") || is("Hidden") || !is_for_desktop || is("Terminal") {
        return None;
    }
    let language = locale.split('_').next().unwrap_or_default();
    let mut names = Vec::new();
    for key in [format!("Name[{locale}]"), format!("Name[{language}]"), "Name".into()] {
        if let Some(name) = values.get(key.as_str()).map(|name| unescape(name))
            && !name.is_empty()
            && !names.contains(&name)
        {
            names.push(name);
        }
    }
    let command = split_command(&unescape(values.get("Exec")?), names.first()?)?;
    let window_class = values.get("StartupWMClass").filter(|class| !class.is_empty()).map(|class| unescape(class));
    Some(Application { id: id.into(), names, command, window_class })
}

fn unescape(value: &str) -> String {
    let (mut text, mut chars) = (String::new(), value.chars());
    while let Some(c) = chars.next() {
        if c != '\\' {
            text.push(c);
            continue;
        }
        match chars.next() {
            Some('s') => text.push(' '),
            Some('n') => text.push('\n'),
            Some('t') => text.push('\t'),
            Some('r') => text.push('\r'),
            Some('\\') | None => text.push('\\'),
            // Others, such as `\"`, are for the command line.
            Some(other) => text.extend(['\\', other]),
        }
    }
    text
}

/// Splits an `Exec` line. Its places for files, such as `%U`, stay empty. `None` if a quote is open.
fn split_command(line: &str, name: &str) -> Option<Vec<String>> {
    let (mut words, mut word, mut started, mut quoted) = (Vec::new(), String::new(), false, false);
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            '\\' if quoted => word.push(chars.next()?),
            '%' => match chars.next()? {
                '%' => word.push('%'),
                'c' => word.push_str(name),
                _ => continue,
            },
            c if c.is_whitespace() && !quoted => {
                if started || !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
                started = false;
            }
            c => word.push(c),
        }
    }
    if started || !word.is_empty() {
        words.push(word);
    }
    (!quoted && !words.is_empty()).then_some(words)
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
