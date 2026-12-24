//! What it takes to carry out an action of a turn, whether the decision is complete or still being written.

use super::fence::millis;
use super::perform::preview_point;
use super::{Shared, State};
use crate::clock::monotonic_ms;
use crate::models::{AssistantState, DesktopAction, ScreenFrame, TurnEvent};
use crate::safety::{SafetyAssessment, Target};
use crate::trace::{self, Stage};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// The turn was cancelled.
pub(super) struct Cancelled;

#[derive(Clone)]
pub(super) struct Hand {
    pub shared: Arc<Shared>,
    pub cancel: CancellationToken,
    pub instruction: String,
    /// It takes back the last step, and does none of its own.
    pub is_undoing: bool,
    pub started_ms: f64,
    pub has_acted: Arc<AtomicBool>,
}

impl Hand {
    /// The same, but it can be stopped without the turn.
    pub fn child(&self) -> Self {
        Self { cancel: self.cancel.child_token(), ..self.clone() }
    }

    pub fn live(&self) -> Result<(), Cancelled> {
        if self.cancel.is_cancelled() { Err(Cancelled) } else { Ok(()) }
    }

    /// Changes the shared state, unless the turn was cancelled. Cancelling takes the same lock, so
    /// listeners never hear from a turn after its interruption.
    pub fn with_state(&self, change: impl FnOnce(&mut State)) -> Result<(), Cancelled> {
        let mut state = self.shared.state();
        self.live()?;
        change(&mut state);
        Ok(())
    }

    /// Tells the user what is about to happen.
    pub fn announce(&self, action: &DesktopAction, frame: &ScreenFrame, status: &str) -> Result<(), Cancelled> {
        let label = if action.reason.is_empty() { status } else { &action.reason }.to_owned();
        self.with_state(|state| {
            if !self.has_acted.swap(true, Ordering::Relaxed) {
                state.samples.intent_to_first_action.push(monotonic_ms() - self.started_ms);
            }
            self.shared.step_begins(&mut state.progress, action);
            if self.is_undoing {
                state.steps.try_last();
            } else {
                state.steps.begin(action, frame);
            }
            state.set_assistant(AssistantState::Acting { label });
            state.emit(TurnEvent::ActionStarted { action: action.clone(), screen_point: preview_point(action, frame) });
        })
    }

    pub fn target(frame: &ScreenFrame) -> Target<'_> {
        Target { app_name: &frame.frontmost_app, app_id: &frame.frontmost_app_id, window_title: &frame.window_title }
    }

    pub fn assess(&self, action: &DesktopAction, frame: &ScreenFrame) -> SafetyAssessment {
        let started = monotonic_ms();
        let assessment = self.judge(action, frame);
        trace::mark_since(Stage::SafetyChecked, started);
        assessment
    }

    /// The same for an action that has begun and is in the trace already.
    pub fn judge(&self, action: &DesktopAction, frame: &ScreenFrame) -> SafetyAssessment {
        self.shared.safety.assess(action, Self::target(frame), &self.instruction)
    }

    /// How long the user must still leave the mouse and the keyboard alone.
    pub fn user_quiet_left(&self) -> Duration {
        let Some(last) = self.shared.state().last_user_input_ms else { return Duration::ZERO };
        let left_ms = millis(self.shared.config.user_quiet) - (monotonic_ms() - last);
        Duration::from_secs_f64(left_ms.max(0.0) / 1_000.0)
    }

    pub async fn sleep(&self, duration: Duration) -> Result<(), Cancelled> {
        if !duration.is_zero() {
            let _ = self.cancel.run_until_cancelled(tokio::time::sleep(duration)).await;
        }
        self.live()
    }

    /// The screen after an action, for the next one of the same answer. The application gets as much time
    /// to answer as before every look at a result.
    pub async fn look_between(&self) -> Result<Result<ScreenFrame, String>, Cancelled> {
        self.sleep(self.shared.config.settle).await?;
        let now = self.shared.screen.fresh_frame().await;
        self.live()?;
        Ok(now.map_err(|error| error.to_string()))
    }
}
