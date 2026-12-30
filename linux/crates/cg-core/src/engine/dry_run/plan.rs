//! What replay would do on a screen, going by one recorded action. Whatever is not certain goes to the model.

use super::lasting;
use crate::engine::hand::Hand;
use crate::engine::join;
use crate::engine::record::Done;
use crate::key_chord::{KeyChord, Modifier};
use crate::models::{DesktopAction, DesktopActionKind as Kind, ScreenFrame};
use crate::routines::{Does, Recorded, is_unsaid_content};
use crate::safety::{self, RiskTier, apps::AppClass};
use crate::text::fold_words;
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Plan {
    Act,
    /// A switch is right already.
    Nothing,
    NotFound,
    Left(Rule),
}

/// Why an action goes to the model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Rule {
    NotRepeatable,
    OtherApp,
    Lasting,
    /// The safety rules ask the user about it, or forbid it.
    Guarded,
    PartlyRead,
    SeveralAlike,
    OutOfReach,
    Unnamed,
    SwitchUnclear,
    NotAfterText,
    NoField,
    /// The model did something else before it, so its screen never came.
    Passed,
}

impl Rule {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotRepeatable => "the recording does not say how to repeat it",
            Self::OtherApp => "another app was in front",
            Self::Lasting => "it can send, post, publish, delete, discard, pay or sign out",
            Self::Guarded => "Skyplane asks before it, or never does it",
            Self::PartlyRead => "the window could not be read completely",
            Self::SeveralAlike => "several controls could be meant",
            Self::OutOfReach => "a click would not reach the control",
            Self::Unnamed => "the step does not name this link or list item",
            Self::SwitchUnclear => "it was not clear whether the switch was on",
            Self::NotAfterText => "Enter or Space did not come right after a text in the same field",
            Self::NoField => "no text field had the keyboard, so the key could be a shortcut",
            Self::Passed => "the model had already gone another way",
        }
    }
}

/// `typed_on` is the screen on which the text right before it was typed, if there was one.
pub(super) fn plan(recorded: &Recorded, instruction: &str, on: &ScreenFrame, typed_on: Option<&ScreenFrame>) -> Plan {
    if matches!(recorded.does, Does::NotRepeatable(_)) {
        return Plan::Left(Rule::NotRepeatable);
    }
    if recorded.app.is_empty() || recorded.app != on.frontmost_app_id {
        return Plan::Left(Rule::OtherApp);
    }
    let action = action(recorded);
    // Nothing that the user said allows replay more than any other action.
    let tier = safety::assess(&action, Hand::target(on), "").tier;
    let is_guarded = match recorded.does {
        // In a mail or chat application every click is asked about. The label tells more.
        Does::Control { .. } => tier == RiskTier::Forbidden,
        _ => !tier.needs_no_answer(),
    };
    if is_guarded {
        return Plan::Left(Rule::Guarded);
    }
    let rule = match &recorded.does {
        Does::Control { role, label, is_on, .. } => {
            if lasting::is_click(label, instruction, on) {
                Some(Rule::Lasting)
            } else if is_unsaid_content(role, label, instruction) {
                Some(Rule::Unnamed)
            } else {
                return control(recorded.kind, role, label, *is_on, on);
            }
        }
        Does::Keys(_) => key(&action, instruction, on, typed_on),
        Does::Text(text) if text.trim().is_empty() => confirms(instruction, on, typed_on),
        Does::Text(_) => (join::activates(&action) && lasting::is_enter(instruction, on)).then_some(Rule::Lasting),
        Does::Open(name) => lasting::has_word(name).then_some(Rule::Lasting),
        Does::Desktop(_) | Does::Routine(_) => None,
        Does::NotRepeatable(_) => Some(Rule::NotRepeatable),
    };
    rule.map_or(Plan::Act, Plan::Left)
}

fn control(kind: Kind, role: &str, label: &str, wanted: Option<bool>, on: &ScreenFrame) -> Plan {
    // A page is somewhere in the window, and nobody knows where.
    let Some(all) = on.controls.as_ref().filter(|all| all.is_whole() && all.page.is_none()) else {
        return Plan::Left(Rule::PartlyRead);
    };
    let mut alike = all.named.iter().filter(|control| control.role == role && control.label == label);
    let Some(target) = alike.next() else { return Plan::NotFound };
    if !target.is_reachable || target.place.is_none_or(|place| !all.window.contains(place.center())) {
        return Plan::Left(Rule::OutOfReach);
    }
    if alike.next().is_some() || all.only(label) != Some(target) {
        return Plan::Left(Rule::SeveralAlike);
    }
    let turns = matches!(kind, Kind::Click | Kind::DoubleClick);
    match (wanted, target.is_on) {
        (Some(wanted), Some(is_on)) if wanted == is_on => Plan::Nothing,
        (Some(_), Some(_)) if kind == Kind::Click => Plan::Act,
        (None, None) => Plan::Act,
        (None, Some(_)) if !turns => Plan::Act,
        _ => Plan::Left(Rule::SwitchUnclear),
    }
}

fn key(press: &DesktopAction, instruction: &str, on: &ScreenFrame, typed_on: Option<&ScreenFrame>) -> Option<Rule> {
    let Some(chord) = join::chord(press) else { return Some(Rule::NotRepeatable) };
    let is_shortcut = chord.modifiers.iter().any(|held| *held != Modifier::Shift);
    if join::activates(press) {
        // With another key, Enter sends in many applications, also where it alone begins a new line.
        return if chord.modifiers.is_empty() { confirms(instruction, on, typed_on) } else { Some(Rule::Lasting) };
    }
    if join::writes(press) && join::focused(on).is_none() {
        return Some(Rule::NoField);
    }
    // Nobody knows the shortcuts of every application, such as those that send.
    let communicates = matches!(Hand::target(on).class(), AppClass::Mail | AppClass::Chat);
    (is_shortcut && (communicates || lasting::has_word(instruction))).then_some(Rule::Lasting)
}

/// For Enter and Space, which press the button that has the keyboard unless a text is being written.
fn confirms(instruction: &str, on: &ScreenFrame, typed_on: Option<&ScreenFrame>) -> Option<Rule> {
    if !typed_on.is_some_and(|then| join::keeps_field(then, on)) {
        return Some(Rule::NotAfterText);
    }
    lasting::is_enter(instruction, on).then_some(Rule::Lasting)
}

/// The action for the safety rules. It is never carried out, and has no place.
fn action(recorded: &Recorded) -> DesktopAction {
    let action = DesktopAction::new(recorded.kind);
    match recorded.does.clone() {
        Does::Control { label, held, .. } => DesktopAction { reason: label, modifiers: held, ..action },
        Does::Keys(keys) => DesktopAction { key: Some(keys), ..action },
        Does::Text(text) | Does::Routine(text) => DesktopAction { text: Some(text), ..action },
        Does::Open(name) => DesktopAction { app_name: Some(name), ..action },
        Does::Desktop(control) => DesktopAction { control: Some(control), ..action },
        Does::NotRepeatable(_) => action,
    }
}

/// Whether the model did exactly what is recorded.
pub(super) fn is_done_by(recorded: &Recorded, done: &Done) -> bool {
    let action = &done.action;
    let is = |name: &Option<String>, recorded: &str| name.as_deref().is_some_and(|name| name == recorded);
    match &recorded.does {
        Does::Control { role, label, held, .. } => {
            let keys = |names: &[String]| names.iter().map(|name| Modifier::parse(name)).collect::<BTreeSet<_>>();
            let target = join::control_at(&done.on, action);
            action.kind == recorded.kind
                && target.is_some_and(|target| target.role == *role && target.label == *label)
                && keys(held) == keys(&action.modifiers)
        }
        Does::Keys(keys) => {
            action.kind == Kind::PressKey && join::chord(action).is_some_and(|chord| Some(chord) == KeyChord::parse(keys, &[]))
        }
        Does::Text(text) => action.kind == Kind::TypeText && is(&action.text, text),
        Does::Open(name) => {
            // The capitals of an application do not matter, and those of an address can.
            let is_app = !name.contains(['/', '.']);
            let is_same_app = || action.app_name.as_deref().is_some_and(|other| fold_words(other) == fold_words(name));
            action.kind.opens() && (is(&action.app_name, name) || is_app && is_same_app())
        }
        Does::Desktop(control) => action.control == Some(*control),
        Does::Routine(name) => {
            action.kind == Kind::RunRoutine && action.text.as_deref().is_some_and(|other| fold_words(other) == fold_words(name))
        }
        Does::NotRepeatable(_) => false,
    }
}

/// Whether the model may have done what is recorded in the way that this screen asked for, such as opening today's newest
/// email instead of the one from the day it was taught.
pub(super) fn is_alike(recorded: &Recorded, done: &Done) -> bool {
    let has_role = |role: &str| join::control_at(&done.on, &done.action).is_none_or(|target| target.role == role);
    recorded.kind == done.action.kind && !matches!(&recorded.does, Does::Control { role, .. } if !has_role(role))
}
