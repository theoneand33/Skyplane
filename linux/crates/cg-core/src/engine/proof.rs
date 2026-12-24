//! Whether the screen itself shows that the last actions of a request did what they were meant to, so that
//! the model does not have to look once more only to say so.
//!
//! The model says which answer is the last one. That something changed proves nothing, since an error message
//! is a change too. So only what can be read off counts: a text is the content of a field, and what was
//! clicked is now on instead of off, or the other way round. After anything else the model looks again.

use super::join;
use crate::models::{DesktopAction, DesktopActionKind as Kind, ScreenFrame};
use crate::safety::RiskTier;
use crate::text::whole_value;

/// An action that ran and reported success.
pub(super) struct Step {
    pub action: DesktopAction,
    /// The screen it was judged on.
    pub on: ScreenFrame,
    pub tier: RiskTier,
}

/// Whether all `steps` of an answer show their effect, the last one on the screen `now`.
pub(super) fn shows(steps: &[Step], now: &ScreenFrame) -> bool {
    let after = steps.iter().skip(1).map(|next| (Some(&next.action), &next.on)).chain([(None, now)]);
    !steps.is_empty() && steps.iter().zip(after).all(|(step, (next, after))| took_effect(step, next, after))
}

fn took_effect(step: &Step, next: Option<&DesktopAction>, after: &ScreenFrame) -> bool {
    let Step { action, on, tier } = step;
    if !matches!(tier, RiskTier::Safe | RiskTier::Reversible) || join::lost_ground(on, after).is_some() {
        return false;
    }
    match action.kind {
        // Before the text it was checked that the right field has the keyboard.
        Kind::Click | Kind::PressKey if next.is_some_and(|next| matches!(next.kind, Kind::TypeText | Kind::PressKey)) => true,
        Kind::Click => was_switched(action, on, after),
        // What a line break or a tab did cannot be read off the field.
        Kind::TypeText if join::stays_in_field(action) => {
            // The end of a long text could be missing.
            let Some(shown) = whole_value(action.text.as_deref().unwrap_or_default()) else { return false };
            let count = |frame: &ScreenFrame| frame.ax_summary.matches(&shown).count();
            join::keeps_field(on, after) && count(after) > count(on)
        }
        _ => false,
    }
}

fn was_switched(click: &DesktopAction, on: &ScreenFrame, after: &ScreenFrame) -> bool {
    let (Some(was), Some(is)) = (join::control_at(on, click), join::control_at(after, click)) else { return false };
    was.is_same(is) && was.is_on.is_some() && is.is_on.is_some() && was.is_on != is.is_on
}
