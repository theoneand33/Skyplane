//! Replacing all of a field without the keyboard.
//!
//! An answer does that with "select all" and a text. Many fields take a text from outside too, at once and wherever the
//! keyboard goes meanwhile. So "select all" waits until the text after it is known, and if the field takes that, neither
//! is typed. If not, both are, as if nothing had been tried: "select all" also covers what a failed try left there.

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
        // As the executor types them.
        let text = typing.text.as_deref().unwrap_or_default().replace("\r\n", "\n");
        let is_harmless = |action| self.assess(action, on).tier.needs_no_answer();
        if typing.kind != Kind::TypeText || text.is_empty() || !is_harmless(select) || !is_harmless(typing) {
            return Ok(None);
        }
        let shared = &self.shared;
        let _in_use = shared.desktop_in_use.lock().await;
        self.announce(typing, on, typing.kind.as_str())?;
        let started = monotonic_ms();
        // Not cut off by a stop: it is over in a moment, and nobody would know what is in the field.
        if !shared.desktop.replace_text(&text, on).await {
            shared.state().steps.drop(typing);
            self.live()?;
            return Ok(None);
        }
        shared.log(typing, on, None);
        let ended_ms = monotonic_ms();
        let ran = |action: &DesktopAction, detail: String, took_ms| Ran {
            action: action.clone(),
            on: on.clone(),
            performed: ActionOutcome::success(action, detail).took(took_ms).into(),
            part: None,
            ended_ms,
        };
        let count = text.chars().count();
        Ok(Some([
            ran(select, "Not pressed, since the text replaced all of the field without it".into(), 0.0),
            ran(typing, format!("Replaced all of the field with {count} chars"), ended_ms - started),
        ]))
    }
}
