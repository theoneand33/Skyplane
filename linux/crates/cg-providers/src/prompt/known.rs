//! What a conversation knows of a window's controls, and the ids by which it can name them.

use super::changes::{Entry, Matches, Place, entries};
use crate::decision::Places;
use cg_core::models::Rect2D;

/// The controls that a conversation was told last.
#[derive(Debug, Clone, PartialEq)]
pub struct Known {
    list: String,
    /// The id of each control in it.
    ids: Vec<u32>,
    /// The next free id. None is used twice in a conversation, since the model still has the old messages.
    next: u32,
}

impl Default for Known {
    fn default() -> Self {
        Self { list: String::new(), ids: Vec::new(), next: 1 }
    }
}

impl Known {
    /// The same conversation when it is unclear what it knows.
    pub fn forgotten(&self) -> Self {
        Self { next: self.next, ..Self::default() }
    }

    /// The next list. Each control gets the id that `kept` gives, or a new one.
    fn then(&self, list: String, kept: impl Fn(usize) -> Option<u32>) -> Self {
        let mut next = self.next;
        let mut new = || {
            next += 1;
            next - 1
        };
        let ids = (0..entries(&list).len()).map(|control| kept(control).unwrap_or_else(&mut new)).collect();
        Self { list, ids, next }
    }

    /// What the model is told of the list `now`, and what it knows then. A control that is certain to be on both lists keeps its id.
    pub(super) fn tell(&self, now: String) -> (Told, Self) {
        let matches = Matches::new(&self.list, &now);
        let known = self.then(now.clone(), |control| matches.from[control].map(|was| self.ids[was]));
        let changes = matches.tell(&self.ids, &known.ids);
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
        let mut ids = self.ids.iter();
        let line = |line| match Entry::new(line) {
            Some(entry) => ids.next().map(|id| format!("{}#{id} {}", entry.indent(), entry.describe())).unwrap_or_default(),
            None => line.to_owned(),
        };
        self.list.lines().map(line).collect::<Vec<_>>().join("\n")
    }

    /// Where each control is, in pixels of the picture.
    pub(super) fn places(&self) -> Places {
        let place = |(id, entry): (u32, Entry)| {
            let Place { x, y, width, height } = entry.place?;
            let [x, y, width, height] = [x, y, width, height].map(f64::from);
            Some((id, Rect2D::new(x - width / 2.0, y - height / 2.0, width, height)))
        };
        self.controls().filter_map(place).collect()
    }
}

pub(super) enum Told {
    Whole(String),
    Changes(String),
}
