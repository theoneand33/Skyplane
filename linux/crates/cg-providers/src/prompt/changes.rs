//! What is different between two lists of a window's controls.

use std::collections::HashMap;

/// Tells how to get from the list `before` to the list `now`, or nothing if they are the same. A control is
/// known by its role and name. There is no answer if those do not tell which of several is meant, or if the
/// whole list is not much longer.
pub(super) fn changes(before: &str, now: &str) -> Option<String> {
    let (old, new) = (by_name(before), by_name(now));
    let mut lines = Vec::new();
    for (name, line) in now.lines().map(entry) {
        match (old.get(name).map(Vec::as_slice), &new[name][..]) {
            (Some(was), is) if was == is => {}
            (None, _) => lines.push(format!("new: {line}")),
            (Some([_]), [_]) => lines.push(format!("now: {line}")),
            _ => return None,
        }
    }
    let mut gone: Vec<&str> = before.lines().map(|line| entry(line).0).filter(|name| !new.contains_key(name)).collect();
    gone.dedup();
    lines.extend(gone.into_iter().map(|name| format!("gone: {name}")));
    let text = lines.join("\n");
    (text.len() * 2 < now.len()).then_some(text)
}

/// The lines of each name.
fn by_name(list: &str) -> HashMap<&str, Vec<&str>> {
    let mut lines: HashMap<&str, Vec<&str>> = HashMap::new();
    for (name, line) in list.lines().map(entry) {
        lines.entry(name).or_default().push(line);
    }
    lines
}

/// The role and name of a control, and its line without the number, which is only its place in the list.
fn entry(line: &str) -> (&str, &str) {
    let line = line.trim();
    let line = match line.strip_prefix('[').and_then(|rest| rest.split_once("] ")) {
        Some((number, rest)) if number.bytes().all(|digit| digit.is_ascii_digit()) => rest,
        _ => line,
    };
    let end = [" val=\"", " focused", " disabled", " @("].iter().filter_map(|mark| line.find(mark)).min();
    (&line[..end.unwrap_or(line.len())], line)
}
