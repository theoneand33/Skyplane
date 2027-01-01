//! Replacing all of a field without the keyboard.
//!
//! An answer does that with "select all" and a text. Many fields take a text from outside too, at once and wherever the
//! keyboard goes meanwhile. So "select all" waits until the text after it is known, and if the field takes that, neither
//! is typed. If not, both are, as if nothing had been tried: "select all" also covers what a failed try left there.
//!
//! Many applications cannot undo that, so the old text is kept with the step, and "undo that" gives it back in the same way.

use super::early::Ran;
use super::hand::{Cancelled, Hand};
use super::join;
use crate::clock::monotonic_ms;
use crate::models::{ActionOutcome, DesktopAction, DesktopActionKind as Kind, ScreenFrame};

impl Hand {
    /// Whether a text after `press` could go to the field itself, so that `press` should wait for it.
    pub fn may_replace(&self, press: &DesktopAction, on: &ScreenFrame) -> bool {
        self.shared.config.sets_text
            && press.kind == Kind::PressKey
            && join::selects_all(press)
            && join::focused(on).is_some_and(|field| field.can_be_set)
    }

    /// Does what `select` and then `typing` are for, both judged `on` this screen. `None` if they have to be typed.
    pub async fn replace(
        &self,
        select: &DesktopAction,
        typing: &DesktopAction,
        on: &ScreenFrame,
    ) -> Result<Option<[Ran; 2]>, Cancelled> {
        let text = as_typed(typing);
        let is_harmless = |action| self.assess(action, on).tier.needs_no_answer();
        if typing.kind != Kind::TypeText || text.is_empty() || !is_harmless(select) || !is_harmless(typing) {
            return Ok(None);
        }
        let detail = format!("Replaced all of the field with {} chars", text.chars().count());
        let _in_use = self.shared.desktop_in_use.lock().await;
        // Before it happens, so that the step is known also if it is stopped meanwhile.
        self.announce(typing, on, typing.kind.as_str())?;
        let Some((old, typed)) = self.give(typing, &text, None, on, detail).await else {
            self.shared.state().steps.drop(typing);
            // It is announced again when it is typed.
            self.with_state(|state| self.shared.step_withdrawn(&mut state.progress, typing))?;
            return Ok(None);
        };
        self.shared.state().steps.replaced(&typing.id, old);
        let detail = "Not pressed, since the text replaced all of the field without it";
        let selected = Ran { action: select.clone(), performed: ActionOutcome::success(select, detail).into(), ..typed.clone() };
        Ok(Some([selected, typed]))
    }

    /// Gives the field on this screen the text `old` back, which `replaced` took the place of. That needs no yes, whatever it
    /// says: no key is pressed, and it was there before. `None` if the field did not take it, or holds something else by now.
    pub async fn put_back(&self, old: String, replaced: &DesktopAction, on: &ScreenFrame) -> Result<Option<Ran>, Cancelled> {
        let reason = "Put the old text back".into();
        let typing = DesktopAction { text: Some(old.clone()), reason, ..DesktopAction::new(Kind::TypeText) };
        let detail = "Put back what was in the field before".into();
        let _in_use = self.shared.desktop_in_use.lock().await;
        self.live()?;
        let Some((_, ran)) = self.give(&typing, &old, Some(&as_typed(replaced)), on, detail).await else { return Ok(None) };
        // Only now: after one that did not happen, the step is as it was and can still be undone.
        self.announce(&typing, on, typing.kind.as_str())?;
        Ok(Some(ran))
    }

    /// Does `typing` by giving its `text` to the field itself. Returns what was in it, too, or `None` if it is not done.
    async fn give(
        &self,
        typing: &DesktopAction,
        text: &str,
        only_over: Option<&str>,
        on: &ScreenFrame,
        detail: String,
    ) -> Option<(String, Ran)> {
        let shared = &self.shared;
        let started = monotonic_ms();
        // Not cut off by a stop: it is over in a moment, and nobody would know what is in the field.
        let old = shared.desktop.replace_text(text, only_over, on).await?;
        shared.log(typing, on, None);
        let ended_ms = monotonic_ms();
        let performed = ActionOutcome::success(typing, detail).took(ended_ms - started).into();
        Some((old, Ran { action: typing.clone(), on: on.clone(), performed, part: None, ended_ms }))
    }
}

/// The text of `typing` as the executor types it.
fn as_typed(typing: &DesktopAction) -> String {
    typing.text.as_deref().unwrap_or_default().replace("\r\n", "\n")
}
