//! Tasks of several steps that the user teaches once and has done again by saying their name.
//!
//! A routine keeps what the user asked for in each step and what Skyplane then did, in words. It keeps no
//! places on the screen and none of the user's permissions: every step is decided on the screen of that moment.

use crate::confirmation::{ConfirmationReply, classify};
use crate::desktop_request::{self, without_politeness};
use crate::memory::{MemoryError, MemoryScope, MemoryStore, Note};
use crate::models::{ActionOutcome, DesktopActionKind as Kind};
use crate::text::{fold_words, patterns};
use crate::voice_sleep::should_stop_voice;
use serde::{Deserialize, Serialize};

const MAX_NAME_LENGTH: usize = 60;

#[derive(Debug, Clone, PartialEq)]
pub struct Routine {
    pub name: String,
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Step {
    /// What the user asked for, in their own words.
    pub instruction: String,
    /// What was done for it, as the labels of the actions.
    pub actions: Vec<String>,
}

impl Step {
    pub fn new(instruction: &str, outcomes: &[ActionOutcome]) -> Self {
        let counts = |outcome: &&ActionOutcome| outcome.succeeded && outcome.kind != Kind::Wait && !outcome.reason.is_empty();
        Self {
            instruction: instruction.to_owned(),
            actions: outcomes.iter().filter(counts).map(|outcome| outcome.reason.clone()).collect(),
        }
    }

    /// This step with what finished it, and with what the user had to add for that.
    pub fn and(mut self, added: Option<&str>, rest: Self) -> Self {
        if let Some(added) = added {
            self.instruction = format!("{} ({added})", self.instruction);
        }
        self.actions.extend(rest.actions);
        self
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

/// What the user can say to teach a routine, in English and Spanish.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    /// The next instructions are the steps of a new one. It may have its name already.
    Teach(Option<String>),
    Save(Option<String>),
    /// Gives up the one that is being taught.
    Discard,
}

pub fn parse(text: &str) -> Option<Request> {
    let text = without_politeness(text);
    let teach = patterns![
        r"(?i)^(?:(?:let\s+me\s+|i(?:['’]ll|\s+will|\s+want\s+to)\s+)?teach(?:\s+you)?|learn|record|create)\s+(?:a\s+)?(?:new\s+)?routine(?:\s+(?:called|named)\s+(.+))?$",
        r"(?i)^(?:(?:te\s+)?(?:voy\s+a\s+|quiero\s+)?ense[ñn](?:o|ar|arte)|aprende|graba|crea)\s+(?:una\s+)?(?:nueva\s+)?rutina(?:\s+llamada\s+(.+))?$"
    ];
    let save = patterns![
        r"(?i)^save\s+(?:(?:the|this|that|my)\s+)?routine(?:\s+(?:as|called|named)\s+(.+))?$",
        r"(?i)^save\s+(?:(?:this|that|it)\s+)?as\s+(?:a\s+|the\s+)?routine(?:\s+(?:called|named))?(?:\s+(.+))?$",
        r"(?i)^gu[aá]rda(?:r|l[ao])?\s+(?:(?:la|esta)\s+)?rutina(?:\s+como\s+(.+))?$",
        r"(?i)^gu[aá]rda(?:r|l[ao])?\s+(?:(?:esto|eso)\s+)?como\s+(?:una\s+)?rutina(?:\s+llamada)?(?:\s+(.+))?$"
    ];
    let discard = patterns![
        r"(?i)^(?:cancel|discard|forget)\s+(?:(?:the|this|that)\s+)?routine$",
        r"(?i)^(?:cancela|descarta|olvida)r?\s+(?:(?:la|esta)\s+)?rutina$"
    ];
    let name = |form: &crate::text::Pattern| {
        let name = form.capture(&text)?.trim_matches(|c: char| !c.is_alphanumeric());
        (!name.is_empty()).then(|| name.to_owned())
    };
    let find = |forms: &'static [crate::text::Pattern]| forms.iter().find(|form| form.find(&text).is_some());
    if let Some(form) = find(teach) {
        return Some(Request::Teach(name(form)));
    }
    if let Some(form) = find(save) {
        return Some(Request::Save(name(form)));
    }
    find(discard).map(|_| Request::Discard)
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

/// Whether `text` only asks to go on with what did not get finished.
pub fn goes_on(text: &str) -> bool {
    const WORDS: &[&str] = &["continue", "go on", "keep going", "resume", "continua", "continuar", "sigue", "reanuda"];
    WORDS.contains(&fold_words(&without_politeness(text)).as_str())
}

/// Whether a routine can have this name: one that already means something would never be heard as a name, or no
/// longer do what it does now.
pub fn is_free(name: &str) -> bool {
    name.chars().count() <= MAX_NAME_LENGTH
        && !should_stop_voice(name)
        && classify(name, None) == ConfirmationReply::NewInstruction
        && desktop_request::parse(name).is_none()
        && parse(name).is_none()
}
