//! What exactly was done for a step of a routine, so that it could be done again without the model.
//!
//! It goes into the database. So it holds no title of a window, nothing that is written in a field and no place on the
//! screen, and a text only if the user said it word for word when they taught the step. The label of a link or a list item
//! is often content, so that has to be said too.

use crate::desktop_control::DesktopControl;
use crate::desktop_request::websites_in;
use crate::models::DesktopActionKind as Kind;
use crate::secrets;
use crate::text::{contains_phrase, fold_words};
use serde::{Deserialize, Serialize};

/// One action, as it is saved.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Recorded {
    #[serde(with = "kind")]
    pub kind: Kind,
    /// The id of the application that was in front. Empty if it is not known.
    pub app: String,
    pub does: Does,
    /// What the screen showed before the next action. `None` if nobody looked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown: Option<Shown>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Does {
    /// Uses the pointer on the only control with this role and label.
    #[serde(rename_all = "camelCase")]
    Control {
        role: String,
        label: String,
        /// Whether a switch was on after it. `None` for anything that is no switch.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        is_on: Option<bool>,
        /// The modifier keys that were held meanwhile.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        held: Vec<String>,
    },
    /// Presses keys, written as in `ctrl+shift+g`.
    Keys(String),
    Text(String),
    /// Opens the application with this name, or this address.
    Open(String),
    Desktop(DesktopControl),
    /// Runs another routine.
    Routine(String),
    NotRepeatable(Why),
}

/// Why an action cannot be done again without the model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Why {
    /// It depends on places or on what is on the screen, such as a scroll, a drag, a drawing or a script.
    NoFixedWay,
    /// It is not known that anything with a name was there.
    NothingNamed,
    /// Several controls have the same role and label.
    SeveralAlike,
    /// It is not known whether the switch was on or off after it.
    SwitchUnclear,
    /// The user did not say this text or address word for word, or not the label of this link or list item.
    NotSaid,
    /// It would tell something that has to stay private.
    Private,
    UnknownKey,
    UnknownApp,
    /// It was stopped or failed on the way, so it may have happened, or only a part of it.
    CutOff,
}

/// What can be checked again after an action.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Shown {
    /// The id of the application in front.
    pub app: String,
    /// `None` if the desktop does not tell, or if another application is in front.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change: Option<Change>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Change {
    /// A dialog or a menu opened in the window.
    Opened,
    /// A dialog or a menu closed in the window.
    Closed,
    /// Another window of the same application is in front. Many dialogs are windows of their own.
    OtherWindow,
    Nothing,
}

/// An action of a turn that is over. It may hold more than may be saved, so only [`Deed::told`] gives it out.
#[derive(Debug, Clone, PartialEq)]
pub struct Deed {
    pub(crate) recorded: Recorded,
    /// What the user must have said for it to be saved.
    pub(crate) words: Option<String>,
}

impl Deed {
    /// What may be saved of it in a step that the user taught with `instruction`.
    pub fn told(&self, instruction: &str) -> Recorded {
        let is_said = |words: &String| match self.recorded.does {
            // "Press N" means the key, however it is written.
            Does::Keys(_) => contains_phrase(&instruction.to_lowercase(), words),
            _ => contains_phrase(instruction, words) || websites_in(instruction).contains(words),
        };
        let without = |why| Recorded { does: Does::NotRepeatable(why), ..self.recorded.clone() };
        let is_unsaid_content = match &self.recorded.does {
            Does::Control { role, label, .. } => is_unsaid_content(role, label, instruction),
            _ => false,
        };
        if is_unsaid_content || !self.words.as_ref().is_none_or(is_said) {
            return without(Why::NotSaid);
        }
        // One secret, such as in a label, would keep the whole routine from being saved.
        if secrets::find(&serde_json::json!(self.recorded).to_string()).is_some() {
            return without(Why::Private);
        }
        self.recorded.clone()
    }
}

/// Roles whose label is often content, such as the subject of an email.
const CONTENT: &[&str] = &["link", "list item"];

/// Whether `label` is probably content that `instruction` does not name.
pub(crate) fn is_unsaid_content(role: &str, label: &str, instruction: &str) -> bool {
    CONTENT.contains(&role) && !names(instruction, label)
}

/// Whether `instruction` has all of `label` in it. Nobody says its capitals and punctuation.
fn names(instruction: &str, label: &str) -> bool {
    let label = fold_words(label);
    !label.is_empty() && contains_phrase(&fold_words(instruction), &label)
}

/// A later version may describe actions in ways that this one does not know. The routine works without them.
pub(super) fn if_known<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Vec<Recorded>, D::Error> {
    Ok(serde_json::from_value(serde_json::Value::deserialize(from)?).unwrap_or_default())
}

/// Every kind by its name. [`Kind::Control`] cannot be read in the usual way, since the model must not choose it.
mod kind {
    use super::Kind;
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(kind: &Kind, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(kind.as_str())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Kind, D::Error> {
        let name = String::deserialize(from)?;
        let mut kinds = Kind::ALL.into_iter().chain([Kind::Control]);
        kinds.find(|kind| kind.as_str() == name).ok_or_else(|| D::Error::custom(format!("unknown action {name}")))
    }
}
