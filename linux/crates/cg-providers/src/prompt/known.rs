//! What a conversation knows of a window's controls, and the ids by which it can name them.

use super::changes::{Entry, Matches, entries};
use crate::decision::Places;
use cg_core::models::Point2D;

/// The controls that a conversation was told last.
#[derive(Debug, Clone, PartialEq)]
pub struct Known {
    list: String,
    /// The id of the control in each line.
    ids: Vec<u32>,
    /// The next free id. None is used twice in a conversation, since the model still has the old messages.
    next: u32,
}

impl Default for Known {
    fn default() -> Self {
        Self { list: String::new(), ids: Vec::new(), next: 1 }
    }
}

impl From<String> for Known {
    fn from(list: String) -> Self {
        Self::default().then(list, |_| None)
    }
}

impl Known {
    /// The list as the model can work it out.
    pub fn list(&self) -> &str {
        &self.list
    }

    /// The same conversation when it is unclear what it knows.
    pub fn forgotten(&self) -> Self {
        Self { next: self.next, ..Self::default() }
    }

    /// The next list. Each line gets the id that `kept` gives, or a new one.
    fn then(&self, list: String, kept: impl Fn(usize) -> Option<u32>) -> Self {
        let mut next = self.next;
        let mut new = || {
            next += 1;
            next - 1
        };
        let ids = (0..list.lines().count()).map(|line| kept(line).unwrap_or_else(&mut new)).collect();
        Self { list, ids, next }
    }

    /// What the model is told of the list `now`, and what it knows then. A control that is on both lists keeps its id.
    pub(super) fn tell(&self, now: String) -> (Told, Self) {
        let matches = Matches::in_context(&self.list, &now);
        let known = self.then(now.clone(), |line| matches.from[line].map(|was| self.ids[was]));
        let changes = matches.tell_ids(&self.ids, &known.ids);
        let told = if self.ids.is_empty() || changes.len() * 2 >= now.len() {
            Told::Whole(known.with_ids())
        } else {
            Told::Changes(changes)
        };
        (told, known)
    }

    fn controls(&self) -> impl Iterator<Item = (u32, Entry<'_>)> {
        self.ids.iter().copied().zip(entries(&self.list))
    }

    fn with_ids(&self) -> String {
        let line = |(id, entry): (u32, Entry)| format!("{}#{id} {}", entry.indent(), entry.describe());
        self.controls().map(line).collect::<Vec<_>>().join("\n")
    }

    /// The middle of each control, in pixels of the picture.
    pub(super) fn places(&self) -> Places {
        let place = |(id, entry): (u32, Entry)| Some((id, Point2D::new(entry.place?.x.into(), entry.place?.y.into())));
        self.controls().filter_map(place).collect()
    }
}

pub(super) enum Told {
    Whole(String),
    Changes(String),
}
