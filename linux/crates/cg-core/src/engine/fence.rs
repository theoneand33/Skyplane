//! Checks, right before input is sent, that the screen is still the one the model decided on.

use super::join;
use super::{EngineConfig, Shared};
use crate::clock::monotonic_ms;
use crate::controls::Control;
use crate::coordinates::hash_distance;
use crate::models::{ScreenFrame, TurnEvent};

/// Why an action must not run any more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Stale {
    /// The model should look again.
    Changed(String),
    /// The frame is too old to be checked at all.
    Expired(String),
}

impl Shared {
    /// Compares the decision's frame with a new capture. `target` is the control that was chosen by
    /// its label: no picture is precise enough to show that it is still there.
    /// `keeps_field` also asks that the same text field has the keyboard. If the user has just `approved`
    /// the action, even an old frame may differ a little: the user saw the screen, and Skyplane's own bar,
    /// which is in the picture on Linux, no longer shows the question.
    pub(super) async fn check_frame(
        &self,
        decided_on: &ScreenFrame,
        target: Option<&Control>,
        keeps_field: bool,
        approved: bool,
    ) -> Result<(), Stale> {
        let lost_field = |now: &ScreenFrame| {
            (keeps_field && !join::keeps_field(decided_on, now)).then(|| "Another field has the keyboard".to_owned())
        };
        let age_ms = monotonic_ms() - decided_on.monotonic_ms;
        let limit_ms = millis(self.config.max_frame_age.max(self.config.max_revalidated_frame_age));
        let (seen, stale) = if age_ms > limit_ms {
            let reason = format!("Frame #{} expired ({age_ms:.0} ms > {limit_ms:.0} ms limit)", decided_on.sequence);
            (decided_on.sequence, Stale::Expired(reason))
        } else {
            match self.screen.fresh_frame().await {
                Err(_) => (decided_on.sequence, Stale::Changed("No recent screen capture available".into())),
                Ok(now) => match difference(decided_on, &now, age_ms, approved, &self.config)
                    .or_else(|| lost_field(&now))
                    .or_else(|| moved(target?, &now))
                {
                    None => return Ok(()),
                    Some(reason) => (now.sequence, Stale::Changed(reason)),
                },
            }
        };
        let (Stale::Changed(reason) | Stale::Expired(reason)) = &stale;
        self.count_stale(decided_on.sequence, seen, reason);
        Err(stale)
    }

    pub(super) fn count_stale(&self, expected_seq: u64, actual_seq: u64, reason: &str) {
        let mut state = self.state();
        state.samples.stale_frames += 1;
        state.emit(TurnEvent::StaleFrameDetected { expected_seq, actual_seq, reason: reason.to_owned() });
    }
}

/// What makes `now` a different screen from `then`, a frame `age_ms` old. For an old frame every
/// detail has to match, and there must be details to match. Only the picture may differ a little if the
/// user `approved`.
pub(super) fn difference(
    then: &ScreenFrame,
    now: &ScreenFrame,
    age_ms: f64,
    approved: bool,
    config: &EngineConfig,
) -> Option<String> {
    let max_age_ms = millis(config.max_frame_age);
    let old = age_ms > max_age_ms;
    if old {
        let newer = now.sequence > then.sequence && now.monotonic_ms > then.monotonic_ms;
        if !newer || monotonic_ms() - now.monotonic_ms > max_age_ms {
            return Some(format!("Frame #{} expired without a newer capture (#{})", then.sequence, now.sequence));
        }
        let details = [&then.frontmost_app, &then.frontmost_app_id, &then.window_title, &then.ax_summary];
        if details.iter().any(|detail| detail.trim().is_empty()) || then.image_width == 0 || then.image_height == 0 {
            return Some(format!("Frame #{} expired and does not say enough about its window to be checked", then.sequence));
        }
    }
    if !same_window(then, now) {
        return Some("Active window changed".into());
    }
    if !same_geometry(then, now) {
        return Some(format!("Display or image size changed since frame #{}", then.sequence));
    }
    let delta = hash_distance(then.perceptual_hash, now.perceptual_hash);
    if delta > if old && !approved { 0 } else { config.max_hash_delta } {
        return Some(format!(
            "Screen content changed (hash delta {delta}) between frame #{} and #{}",
            then.sequence, now.sequence
        ));
    }
    (old && then.ax_summary != now.ax_summary).then(|| format!("Accessibility summary changed since frame #{}", then.sequence))
}

/// Whether `target` is no longer the only control of its name, in the same place.
fn moved(target: &Control, now: &ScreenFrame) -> Option<String> {
    let found = now.controls.as_ref().and_then(|controls| controls.only(&target.label));
    (found != Some(target)).then(|| format!("“{}” is no longer where it was", target.label))
}

fn same_window(a: &ScreenFrame, b: &ScreenFrame) -> bool {
    a.frontmost_app == b.frontmost_app && a.frontmost_app_id == b.frontmost_app_id && a.window_title == b.window_title
}

pub(super) fn same_geometry(a: &ScreenFrame, b: &ScreenFrame) -> bool {
    a.display == b.display && a.image_width == b.image_width && a.image_height == b.image_height
}

/// Whether nothing visible happened between two frames.
pub(super) fn is_unchanged(a: &ScreenFrame, b: &ScreenFrame, max_hash_delta: u32) -> bool {
    same_window(a, b)
        && same_geometry(a, b)
        && a.ax_summary == b.ax_summary
        && hash_distance(a.perceptual_hash, b.perceptual_hash) <= max_hash_delta
}

pub(super) fn millis(duration: std::time::Duration) -> f64 {
    duration.as_secs_f64() * 1_000.0
}
