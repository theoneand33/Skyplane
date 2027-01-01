//! Tasks of several steps that the user teaches once and has done again by saying their name.
//!
//! A routine keeps what the user asked for in each step and what Skyplane then did, in words and as [`Recorded`]
//! actions. It keeps no places on the screen and none of the user's permissions: every step is decided on the screen of
//! that moment. The recorded actions are only compared with what the model does then, in `engine/dry_run`.

mod recorded;

pub(crate) use recorded::is_unsaid_content;
pub use recorded::{Change, Deed, Does, Recorded, Shown, Why};

use crate::memory::{MemoryError, MemoryScope, MemoryStore, Note};
use crate::models::{ActionOutcome, DesktopActionKind as Kind};
use crate::phrases::{courtesy::without_politeness, means_something};
use crate::text::{fold_words, patterns};
use serde::{Deserialize, Serialize};

const MAX_NAME_LENGTH: usize = 60;

#[derive(Debug, Clone, PartialEq)]
pub struct Routine {
    pub name: String,
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Step {
    /// What the user asked for, in their own words.
    pub instruction: String,
    /// What was done for it, as the labels of the actions.
    pub actions: Vec<String>,
    /// The same exactly, in order. Older routines have none.
    #[serde(default, deserialize_with = "recorded::if_known", skip_serializing_if = "Vec::is_empty")]
    pub recorded: Vec<Recorded>,
}

impl Step {
    pub fn new(instruction: &str, outcomes: &[ActionOutcome], deeds: &[Deed]) -> Self {
        Self { instruction: instruction.to_owned(), ..Self::default() }.and(None, outcomes, deeds)
    }

    /// This step with what finished it, and with what the user had to add for that.
    pub fn and(mut self, added: Option<&str>, outcomes: &[ActionOutcome], deeds: &[Deed]) -> Self {
        if let Some(added) = added {
            self.instruction = format!("{} ({added})", self.instruction);
        }
        let counts = |outcome: &&ActionOutcome| outcome.succeeded && outcome.kind != Kind::Wait && !outcome.reason.is_empty();
        self.actions.extend(outcomes.iter().filter(counts).map(|outcome| outcome.reason.clone()));
        self.record(deeds);
        self
    }

    /// Adds what was done for it.
    pub fn record(&mut self, deeds: &[Deed]) {
        self.recorded.extend(deeds.iter().map(|deed| deed.told(&self.instruction)));
    }
}

impl Routine {
    /// `None` if the note holds no routine.
    pub fn read(note: &Note) -> Option<Self> {
        let steps = (note.scope == MemoryScope::Routine).then(|| serde_json::from_str(&note.content).ok())??;
        Some(Self { name: note.key.clone(), steps })
    }

    /// The steps in one line.
    pub fn outline(&self) -> String {
        self.steps.iter().map(|step| step.instruction.as_str()).collect::<Vec<_>>().join(" → ")
    }

    pub fn all(memory: &MemoryStore) -> Result<Vec<Self>, MemoryError> {
        Ok(memory.notes(Some(MemoryScope::Routine))?.iter().filter_map(Self::read).collect())
    }

    /// Takes the place of a routine whose name sounds the same, and tells whether there was one.
    pub fn save(&self, memory: &MemoryStore) -> Result<bool, MemoryError> {
        let known = Self::all(memory)?.into_iter().find(|known| fold_words(&known.name) == fold_words(&self.name));
        let name = known.as_ref().map_or(&self.name, |known| &known.name);
        let steps = serde_json::json!(self.steps).to_string();
        memory.upsert_note(MemoryScope::Routine, name, &steps)?;
        Ok(known.is_some())
    }
}

/// The routine that `text` names, alone or as in "run my morning routine".
pub fn called<'r>(text: &str, routines: &'r [Routine]) -> Option<&'r Routine> {
    let text = without_politeness(text);
    let with_verb = patterns![
        r"(?i)^(?:run|start|play|replay|repeat|do|ejecuta|haz|inicia|repite)\s+(?:(?:the|my|la|mi)\s+)?(?:(?:routine|rutina)\s+)?(.+)$",
        r"(?i)^(?:run|start|play|replay|repeat|do)\s+(?:(?:the|my)\s+)?(.+?)\s+routine$"
    ];
    let names = [Some(text.as_str())].into_iter().chain(with_verb.iter().map(|form| form.capture(&text)));
    names.flatten().map(fold_words).find_map(|name| routines.iter().find(|routine| fold_words(&routine.name) == name))
}

/// Whether a routine can have this name: one that already means something would never be heard as a name, or no
/// longer do what it does now.
pub fn is_free(name: &str) -> bool {
    name.chars().count() <= MAX_NAME_LENGTH && !means_something(name)
}
