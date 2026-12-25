//! Carries out one action, either in a turn's action loop or early, while the model still writes.

use super::fence::Stale;
use super::{Shared, join, log};
use crate::clock::monotonic_ms;
use crate::controls::Control;
use crate::coordinates::ImageMapping;
use crate::models::{ActionOutcome, DesktopAction, DesktopActionKind as Kind, Point2D, ScreenFrame};
use crate::ports::DesktopError;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// Time for the on-screen preview to arrive when the executor moves no pointer of its own.
const PREVIEW: Duration = Duration::from_millis(215);

/// A screen that was looked at for an action this short a time ago is as new as another look could be, which waits
/// as long for the next picture.
const JUST_SEEN_MS: f64 = 60.0;

/// When to check that the screen is still the same, right before the input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Check {
    Never,
    Always,
    /// The screen was looked at for this action, so only if the pointer's way has taken time since.
    IfOlder,
}

#[derive(Debug, Clone)]
pub(super) struct Performed {
    pub outcome: ActionOutcome,
    /// The frame was too old to act on; looking again would not make the model faster.
    pub expired: bool,
}

impl From<ActionOutcome> for Performed {
    fn from(outcome: ActionOutcome) -> Self {
        Self { outcome, expired: false }
    }
}

impl Performed {
    pub(super) fn stale(action: &DesktopAction, stale: Stale) -> Self {
        match stale {
            Stale::Changed(reason) => ActionOutcome::stale(action, format!("Skipped stale action: {reason}")).into(),
            Stale::Expired(reason) => {
                Self { outcome: ActionOutcome::stale(action, format!("Rejected expired frame: {reason}")), expired: true }
            }
        }
    }
}

/// What has to happen between the announcement of an action and its input.
#[derive(Debug, Clone)]
pub(super) struct Lead {
    /// Bring the pointer to the target first.
    pub approach: bool,
    pub check: Check,
    /// Check that this control is still there as well.
    pub target: Option<Control>,
    /// Check that the same text field still has the keyboard as well.
    pub keeps_field: bool,
    /// The user has just allowed this very action.
    pub approved: bool,
}

impl Shared {
    pub(super) async fn perform(
        &self,
        action: &DesktopAction,
        frame: &ScreenFrame,
        lead: Lead,
        cancel: &CancellationToken,
    ) -> Performed {
        let _in_use = self.desktop_in_use.lock().await;
        // A click would only move the cursor, or undo that all of a suggested name is selected.
        if action.named.is_some() && join::has_keyboard(frame, action) {
            self.state().steps.drop(action);
            return ActionOutcome::success(action, "It had the keyboard already").into();
        }
        let performed = self.carry_out(action, frame, lead, cancel).await;
        // One that was skipped is tried again or planned anew, and that is listed.
        if !performed.outcome.skipped_due_to_stale_frame {
            self.log(action, frame, log::problem(&performed.outcome, frame).as_deref());
        }
        performed
    }

    async fn carry_out(&self, action: &DesktopAction, frame: &ScreenFrame, lead: Lead, cancel: &CancellationToken) -> Performed {
        let started = monotonic_ms();
        let failed = |error: DesktopError| match error {
            DesktopError::Cancelled => ActionOutcome::cancelled(action),
            DesktopError::Failed(detail) => ActionOutcome::failure(action, detail).took(monotonic_ms() - started),
        };
        if cancel.is_cancelled() {
            return ActionOutcome::cancelled(action).into();
        }
        if lead.approach {
            match self.desktop.prepare_pointer(action, frame, cancel).await {
                Ok(true) => {}
                Ok(false) => {
                    let _ = cancel.run_until_cancelled(tokio::time::sleep(PREVIEW)).await;
                }
                Err(error) => return failed(error).into(),
            }
        }
        let checks = match lead.check {
            Check::Never => false,
            Check::Always => true,
            Check::IfOlder => monotonic_ms() - frame.monotonic_ms > JUST_SEEN_MS,
        };
        if checks
            && !cancel.is_cancelled()
            && let Err(stale) = self.check_frame(frame, lead.target.as_ref(), lead.keeps_field, lead.approved).await
        {
            self.state().steps.drop(action);
            return Performed::stale(action, stale);
        }
        if cancel.is_cancelled() {
            return ActionOutcome::cancelled(action).into();
        }
        let done = match action.kind {
            Kind::ScrollTo => self.scroll_to(action, frame, cancel).await,
            _ => self.desktop.execute(action, frame, cancel).await,
        };
        let mut outcome = done.unwrap_or_else(failed);
        if action.kind == Kind::TypeText && outcome.succeeded {
            outcome.detail = self.typed(action);
        }
        outcome.into()
    }

    /// Says that the whole text of `action` was typed, and what is missing there all the same.
    pub(super) fn typed(&self, action: &DesktopAction) -> String {
        let text = action.text.as_deref().unwrap_or_default();
        let (count, left_out) = (text.chars().count(), self.desktop.left_out(text));
        if left_out.is_empty() {
            format!("Typed {count} chars")
        } else {
            format!("Typed {count} chars, but left out {left_out}, which no key types on this desktop")
        }
    }
}

/// Where the preview shows that `action` happens. Keyboard input and application switches have no
/// place of their own and are shown near the middle of the display.
pub(super) fn preview_point(action: &DesktopAction, frame: &ScreenFrame) -> Option<Point2D> {
    if let Some(pixel) = action.primary_point() {
        return Some(ImageMapping::from(frame).to_screen(pixel));
    }
    let bounds = frame.display.bounds;
    matches!(action.kind, Kind::OpenApp | Kind::FocusApp | Kind::Scroll | Kind::TypeText | Kind::PressKey)
        .then(|| Point2D::new(bounds.x + bounds.width * 0.5, bounds.y + bounds.height * 0.45))
}

/// Input that is only right for the screen the model saw.
pub(super) fn needs_same_screen(kind: Kind) -> bool {
    kind.uses_coordinates() || matches!(kind, Kind::PressKey | Kind::TypeText)
}
