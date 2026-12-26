//! How much a turn may still do before it gives up or asks the user: steps, waits, and rounds that lead nowhere.

use crate::clock::monotonic_ms;
use crate::engine::fence::{is_unchanged, millis};
use crate::models::{ScreenFrame, WAIT_MS};
use std::time::Duration;

/// Rounds in a row that only look at an unchanged screen.
const MAX_EMPTY: usize = 2;
/// Rounds in which the model asked for something already done.
const MAX_DUPLICATE: usize = 2;

pub(super) struct Budget {
    /// How many steps the turn may take before it asks the user.
    at_once: usize,
    /// That, and as many again each time the user allows it.
    allowed: usize,
    steps: usize,
    max_wait: Duration,
    spent: Spent,
}

/// What a yes of the user gives back.
#[derive(Default)]
struct Spent {
    duplicates: usize,
    empty: usize,
    last_empty: Option<ScreenFrame>,
    /// Time in rounds that only waited.
    waited_ms: f64,
    /// A wait was cut short, or could not begin.
    all_waited: bool,
}

impl Budget {
    pub(super) fn new(at_once: usize, max_wait: Duration) -> Self {
        Self { at_once, allowed: at_once, steps: 0, max_wait, spent: Spent::default() }
    }

    // Steps

    pub(super) fn has_steps(&self) -> bool {
        self.steps < self.allowed
    }

    pub(super) fn steps(&self) -> usize {
        self.steps
    }

    /// How many more steps the user is asked for.
    pub(super) fn at_once(&self) -> usize {
        self.at_once
    }

    /// The number of the last round there can be, in a turn that is in `round`.
    pub(super) fn last_round(&self, round: usize) -> usize {
        self.allowed + (round - self.steps)
    }

    /// The user allowed more. As after a "continue", nothing from before counts against the new steps.
    pub(super) fn extend(&mut self) {
        self.allowed += self.at_once;
        self.spent = Spent::default();
    }

    pub(super) fn count_step(&mut self) {
        self.steps += 1;
    }

    // Waits. A round that only waits is no step.

    pub(super) fn count_wait(&mut self, since_ms: f64) {
        self.spent.waited_ms += monotonic_ms() - since_ms;
    }

    fn wait_left_ms(&self, since_ms: f64) -> f64 {
        millis(self.max_wait) - self.spent.waited_ms - (monotonic_ms() - since_ms)
    }

    /// What is left of the time for waiting, in a round that began at `since_ms`.
    pub(super) fn wait_left(&self, since_ms: f64) -> Duration {
        from_millis(self.wait_left_ms(since_ms))
    }

    pub(super) fn can_wait(&self, since_ms: f64) -> bool {
        !self.spent.all_waited && self.wait_left_ms(since_ms) >= *WAIT_MS.start() as f64
    }

    /// How much of a wait there is time for. `None` if it is not worth it.
    pub(super) fn take_wait(&mut self, wait_ms: i64, since_ms: f64) -> Option<i64> {
        let left_ms = self.wait_left_ms(since_ms);
        let can_wait = self.can_wait(since_ms);
        self.spent.all_waited |= !can_wait || wait_ms as f64 >= left_ms;
        can_wait.then(|| wait_ms.min(left_ms as i64))
    }

    /// Whether a wait was cut short, which proves nothing about what it waited for.
    pub(super) fn has_cut_a_wait(&self) -> bool {
        self.spent.all_waited
    }

    // Rounds that lead nowhere. They tell whether another one is allowed.

    pub(super) fn count_duplicate(&mut self) -> bool {
        self.spent.duplicates += 1;
        self.spent.duplicates < MAX_DUPLICATE
    }

    pub(super) fn count_empty(&mut self) -> bool {
        self.spent.empty += 1;
        self.spent.empty < MAX_EMPTY
    }

    /// Whether something moves on the screen since the last round that did nothing, such as a progress bar.
    pub(super) fn sees_progress(&mut self, now: &ScreenFrame, max_hash_delta: u32) -> bool {
        let moves = self.spent.last_empty.replace(now.clone()).is_some_and(|last| !is_unchanged(now, &last, max_hash_delta));
        if moves {
            self.spent.empty = 0;
        }
        moves
    }

    pub(super) fn has_done_something(&mut self) {
        (self.spent.empty, self.spent.last_empty) = (0, None);
    }
}

fn from_millis(ms: f64) -> Duration {
    Duration::from_secs_f64(ms.max(0.0) / 1_000.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wait_gets_what_is_left_and_then_nothing() {
        let mut budget = Budget::new(3, Duration::from_millis(1_000));
        let now = monotonic_ms();
        assert_eq!(budget.take_wait(200, now), Some(200));
        assert!(!budget.has_cut_a_wait());
        assert!(budget.take_wait(5_000, now).is_some_and(|ms| (900..=1_000).contains(&ms)));
        assert!(budget.has_cut_a_wait() && !budget.can_wait(now) && budget.take_wait(200, now).is_none());
        budget.extend();
        assert!(budget.can_wait(now) && !budget.has_cut_a_wait());
    }

    #[test]
    fn more_steps_forgive_what_led_nowhere() {
        let mut budget = Budget::new(1, Duration::ZERO);
        assert!(budget.count_duplicate() && !budget.count_duplicate() && budget.count_empty() && !budget.count_empty());
        budget.count_step();
        assert!(!budget.has_steps());
        budget.extend();
        assert!(budget.has_steps() && budget.count_duplicate() && budget.count_empty());
        assert_eq!((budget.steps(), budget.last_round(4)), (1, 5));
    }
}
