//! Reads one `.desktop` file.

use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Application {
    /// The file's name without `.desktop`, for example `org.kde.dolphin`.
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

/// `None` when the file is not an application for the menu.
pub fn parse(id: &str, text: &str, locale: &str) -> Option<Application> {
    let group = text.lines().map(str::trim).skip_while(|line| *line != "[Desktop Entry]").skip(1);
    let values: HashMap<&str, &str> = group
        .take_while(|line| !line.starts_with('['))
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.trim_end(), value.trim_start()))
        .collect();
    let is = |key| values.get(key) == Some(&"true");
    let lists_kde = |key| values.get(key).map(|desktops| desktops.split(';').any(|desktop| desktop == "KDE"));
    let hidden = is("NoDisplay") || is("Hidden") || lists_kde("OnlyShowIn") == Some(false) || lists_kde("NotShowIn") == Some(true);
    if values.get("Type") != Some(&"Application") || hidden || is("Terminal") {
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
        text.push(match c {
            '\\' => match chars.next() {
                Some('s') => ' ',
                Some('n') => '\n',
                Some('t') => '\t',
                Some('r') => '\r',
                Some(other) => {
                    // `\\` is one backslash. Others, such as `\"`, are for the command line.
                    if other != '\\' {
                        text.push('\\');
                    }
                    other
                }
                None => '\\',
            },
            c => c,
        });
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
