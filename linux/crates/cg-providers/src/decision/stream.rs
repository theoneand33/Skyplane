//! Finds the finished parts of an answer that is still being written.

use super::{Places, action, annotation, place_of};
use cg_core::models::{DesktopAction, DesktopActionKind};
use cg_core::ports::DecisionChunk;
use cg_core::trace::{self, Stage};
use serde::de::DeserializeOwned;
use serde_json::Value;

/// Collects an answer as it streams in. The pointer can start to move as soon as the first action
/// is complete, well before the model has finished its reply.
#[derive(Debug)]
pub struct DecisionStream {
    text: String,
    actions: List,
    annotations: List,
    status_label: Option<Key>,
    /// How much of the unfinished action's text was reported.
    typed: usize,
    has_aimed: bool,
    /// Where the controls are that it can give by id.
    places: Places,
}

impl Default for DecisionStream {
    fn default() -> Self {
        Self {
            text: String::new(),
            actions: List::named("actions"),
            annotations: List::named("annotations"),
            status_label: Some(Key::named("statusLabel")),
            typed: 0,
            has_aimed: false,
            places: Places::default(),
        }
    }
}

impl DecisionStream {
    /// For an answer to a message that gave the controls ids.
    pub fn placed(places: Places) -> Self {
        Self { places, ..Self::default() }
    }

    /// Whether any of the answer has come.
    pub fn has_begun(&self) -> bool {
        !self.text.is_empty()
    }

    /// Adds the next piece of the answer and returns the parts that it completes.
    pub fn feed(&mut self, delta: &str) -> Vec<DecisionChunk> {
        if self.text.is_empty() && !delta.is_empty() {
            trace::mark(Stage::FirstToken);
        }
        self.text.push_str(delta);
        let mut chunks = Vec::new();
        while let Some(item) = self.actions.next(&self.text) {
            let Some(action) = action(&item, &self.places) else {
                // What follows may rest on it, so nothing after it counts. The finished decision ends there too.
                self.actions.ended = true;
                break;
            };
            if self.actions.used == 0 {
                trace::mark(Stage::FirstActionParsed);
            }
            chunks.push(DecisionChunk::Action { action, index: self.actions.used });
            self.actions.used += 1;
            self.typed = 0;
        }
        // Only the first one: the pointer moves for the others once the one before them is done.
        if !self.has_aimed
            && self.actions.used == 0
            && let Some(action) = self.actions.unfinished(&self.text).and_then(|item| aim(item, &self.places))
        {
            self.has_aimed = true;
            chunks.push(DecisionChunk::Aim(action));
        }
        if let Some(text) = self.actions.unfinished(&self.text).and_then(text_so_far)
            && text.len() > self.typed
        {
            self.typed = text.len();
            chunks.push(DecisionChunk::Text { text, index: self.actions.used });
        }
        while let Some(item) = self.annotations.next(&self.text) {
            chunks.extend(item.as_object().and_then(|item| annotation(item, &self.places)).map(DecisionChunk::Annotation));
        }
        if let Some(at) = self.status_label.as_mut().and_then(|key| key.value_start(&self.text))
            && let Read::Complete(label, _) = read::<String>(&self.text[at..])
        {
            self.status_label = None;
            let label = label.trim();
            if !label.is_empty() {
                chunks.push(DecisionChunk::StatusLabel(label.to_owned()));
            }
        }
        chunks
    }
}

/// A key of the answer's outermost object.
#[derive(Debug)]
struct Key {
    quoted: String,
    /// How much of the text was searched for it.
    searched: usize,
}

impl Key {
    fn named(name: &str) -> Self {
        Self { quoted: format!("\"{name}\""), searched: 0 }
    }

    /// Where the key's value begins, once that has arrived.
    fn value_start(&mut self, text: &str) -> Option<usize> {
        let Some(found) = text[self.searched..].find(&self.quoted) else {
            // The key may have arrived in part.
            self.searched = text.floor_char_boundary(text.len().saturating_sub(self.quoted.len()));
            return None;
        };
        self.searched += found;
        let after_key = text[self.searched + self.quoted.len()..].trim_start();
        let value = after_key.strip_prefix(':')?.trim_start();
        (!value.is_empty()).then(|| text.len() - value.len())
    }
}

/// A list that is read item by item.
#[derive(Debug)]
struct List {
    key: Key,
    /// Where the next item begins; `None` before the list was found.
    at: Option<usize>,
    ended: bool,
    /// How many items were understood. The finished decision counts the same way.
    used: usize,
}

impl List {
    fn named(name: &str) -> Self {
        Self { key: Key::named(name), at: None, ended: false, used: 0 }
    }

    /// The item that is still being written.
    fn unfinished<'t>(&self, text: &'t str) -> Option<&'t str> {
        let at = self.at.filter(|_| !self.ended)?;
        Some(text[at..].trim_start_matches(is_between_items))
    }

    fn next(&mut self, text: &str) -> Option<Value> {
        if self.ended {
            return None;
        }
        let at = match self.at {
            Some(at) => at,
            None => {
                let start = self.key.value_start(text)?;
                self.ended = !text[start..].starts_with('[');
                start + 1
            }
        };
        if self.ended {
            return None;
        }
        self.at = Some(at);
        let item = text[at..].trim_start_matches(is_between_items);
        match read(item) {
            Read::Complete(item_read, length) => {
                self.at = Some(text.len() - item.len() + length);
                Some(item_read)
            }
            Read::Incomplete => None,
            Read::Other => {
                self.ended = true;
                None
            }
        }
    }
}

/// What follows `start` at the beginning of an action.
fn after<'t>(item: &'t str, start: &[&str]) -> Option<&'t str> {
    start.iter().try_fold(item, |rest, expected| rest.trim_start().strip_prefix(expected))
}

/// A click whose place is written already. `None` unless it begins with its kind and both coordinates, or an id.
fn aim(item: &str, places: &Places) -> Option<DesktopAction> {
    let is_short = item.starts_with('[');
    let mut rest = item.strip_prefix(['{', '['])?;
    let mut value = |name: &str| {
        let value = if is_short { rest } else { after(rest, &[name, ":"])? };
        // Without the comma after it, a number may still go on.
        let (value, after) = value.split_once(',')?;
        rest = after;
        Some(value.trim())
    };
    let kind = match value("\"kind\"")? {
        "\"click\"" => DesktopActionKind::Click,
        "\"doubleClick\"" => DesktopActionKind::DoubleClick,
        "\"rightClick\"" => DesktopActionKind::RightClick,
        _ => return None,
    };
    let x = value("\"x\"")?;
    let (x, y): (f64, f64) = match place_of(&serde_json::from_str(x).ok()?, places) {
        Some(place) => place.map(|place| (place.center().x, place.center().y))?,
        None => (x.parse().ok()?, value("\"y\"")?.parse().ok()?),
    };
    (x.is_finite() && y.is_finite()).then(|| DesktopAction { x: Some(x), y: Some(y), ..DesktopAction::new(kind) })
}

fn is_between_items(c: char) -> bool {
    c.is_whitespace() || c == ','
}

/// The text of a `typeText` action that is still being written, as far as it can be read for certain.
/// `None` unless the action begins with its kind and its text, in this order.
fn text_so_far(item: &str) -> Option<String> {
    let inside = after(item, &["{", "\"kind\"", ":", "\"typeText\"", ",", "\"text\"", ":", "\""])
        .or_else(|| after(item, &["[", "\"typeText\"", ",", "\""]))?;
    serde_json::from_str(&format!("\"{}\"", &inside[..whole_characters(inside)])).ok()
}

/// How many bytes of the inside of a JSON string hold only whole characters. Ends at its closing quote.
fn whole_characters(inside: &str) -> usize {
    let bytes = inside.as_bytes();
    let hex = |at: usize| u32::from_str_radix(inside.get(at..at + 4)?, 16).ok();
    let mut at = 0;
    while let Some(byte) = bytes.get(at) {
        let length = match (byte, bytes.get(at + 1)) {
            (b'"', _) => break,
            (b'\\', None) => break,
            (b'\\', Some(b'u')) => match hex(at + 2) {
                None => break,
                // The first half of a character, which only counts with the second one.
                Some(0xD800..=0xDBFF) if bytes.len() < at + 12 => break,
                Some(0xD800..=0xDBFF) => 12,
                Some(_) => 6,
            },
            (b'\\', Some(_)) => 2,
            _ => 1,
        };
        at += length;
    }
    at
}

enum Read<T> {
    /// A value, and how many bytes it took.
    Complete(T, usize),
    Incomplete,
    /// Something else, such as the end of the list.
    Other,
}

fn read<T: DeserializeOwned>(text: &str) -> Read<T> {
    let mut values = serde_json::Deserializer::from_str(text).into_iter::<T>();
    match values.next() {
        Some(Ok(value)) => Read::Complete(value, values.byte_offset()),
        Some(Err(error)) if !error.is_eof() => Read::Other,
        _ => Read::Incomplete,
    }
}
