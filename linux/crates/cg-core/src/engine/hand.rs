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

/// Pause between two looks. A look itself waits for the next picture.
pub(super) const POLL: Duration = Duration::from_millis(25);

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

    /// The screen after an action that ended at `since_ms`. The application gets `limit` to answer, or less if
    /// a look before that shows that it `has_answered`, where that can be seen at all.
    pub async fn look_after(
        &self,
        since_ms: f64,
        limit: Duration,
        mut has_answered: Option<&mut (dyn FnMut(&ScreenFrame) -> bool + Send)>,
    ) -> Result<Result<ScreenFrame, String>, Cancelled> {
        let end_ms = since_ms + millis(limit);
        let mut look_ms = 0.0;
        loop {
            let left_ms = (end_ms - monotonic_ms()).max(0.0);
            // One that would last beyond the end would only hold up the last one.
            let is_last = has_answered.is_none() || left_ms <= millis(POLL) + look_ms;
            self.sleep(if is_last { Duration::from_secs_f64(left_ms / 1_000.0) } else { POLL }).await?;
            let began_ms = monotonic_ms();
            let now = self.shared.screen.fresh_frame().await;
            self.live()?;
            if is_last || now.as_ref().is_ok_and(|now| has_answered.as_mut().is_some_and(|has_answered| has_answered(now))) {
                return Ok(now.map_err(|error| error.to_string()));
            }
            look_ms = monotonic_ms() - began_ms;
        }
    }
}
