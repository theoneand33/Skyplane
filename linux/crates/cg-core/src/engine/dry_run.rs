//! Compares the recorded actions of a routine with what the model did when the routine ran again. It tells whether the
//! routine could be done without the model.
//!
//! It works on notes of what a run did, once that is over. So it cannot send input, and the model never waits for it.
//!
//! The model may do more, less or other things than what is recorded, so the two are lined up first. Every recorded
//! action is judged on the screen that it was due on:
//!
//! - If the model did just that, on the screen it did it on.
//! - If the model did something else, on that screen. Then the model may still come to it, or go on with a later one.
//! - If the model never came to it, on the first screen where it was due, or on the one that the step ended on.
//!
//! What the model did after the last recorded action is told too, since replay would have stopped before it.

mod lasting;
mod plan;
mod wording;

use super::Shared;
use super::record::{Done, Record};
use crate::memory::{Compared, Verdict};
use crate::models::{DesktopActionKind as Kind, ScreenFrame};
use crate::routines::{self, Recorded};
use plan::{Plan, Rule};

/// What the model did when there was nothing left to do for it.
const FINISHED: &str = "nothing more in this step";
/// What replay does after the last recorded action.
const STOPPED: &str = "nothing more is recorded";

/// A step of a routine that was done again.
pub(super) struct Played {
    /// From 1.
    step: usize,
    instruction: String,
    recorded: Vec<Recorded>,
    done: Vec<Done>,
    /// The screen that the model was finished on. `None` if it did not get that far.
    end: Option<ScreenFrame>,
}

impl Played {
    pub fn new(step: usize, taught: &routines::Step, record: Record, is_finished: bool) -> Self {
        // There is nothing to compare with if Skyplane decided by itself.
        let recorded = if record.has_direct { Vec::new() } else { taught.recorded.clone() };
        let (done, latest) = record.into_done();
        Self { step, instruction: taught.instruction.clone(), recorded, done, end: latest.filter(|_| is_finished) }
    }
}

impl Shared {
    /// Compares a run of `routine` in the background and writes that down.
    pub(super) fn compare_later(&self, routine: &str, played: Vec<Played>) {
        if played.iter().all(|step| step.recorded.is_empty()) {
            return;
        }
        let (memory, routine) = (self.memory.clone(), routine.to_owned());
        tokio::task::spawn_blocking(move || {
            let compared: Vec<_> = played.iter().flat_map(compare).collect();
            if !compared.is_empty() {
                // As with the history, a full disk is no reason to bother the user.
                let _ = memory.log_dry_run(&routine, &compared);
            }
        });
    }
}

/// Every recorded action that was due.
fn compare(step: &Played) -> Vec<Compared> {
    let count = step.recorded.len();
    let mut comparison = Comparison {
        step,
        verdicts: vec![None; count],
        first_seen: vec![None; count],
        left_alone: Vec::new(),
        next: 0,
        typed: None,
        more: None,
    };
    for done in &step.done {
        comparison.model_did(done);
    }
    if let Some(end) = &step.end {
        comparison.catch_up(count, end, FINISHED);
    }
    let more = comparison.more.map(|model| Compared {
        step: step.step,
        action: count + 1,
        replay: STOPPED.into(),
        verdict: Verdict::More { model },
    });
    let verdicts = comparison.verdicts.into_iter().zip(&step.recorded).enumerate();
    let compared = verdicts.filter_map(|(at, (verdict, recorded))| {
        Some(Compared { step: step.step, action: at + 1, replay: wording::told(recorded), verdict: verdict? })
    });
    compared.chain(more).collect()
}

struct Comparison<'p> {
    step: &'p Played,
    verdicts: Vec<Option<Verdict>>,
    /// Where the model did something else twice, the second time may have been instead of the next action. This counts
    /// unless the model still comes to that one.
    first_seen: Vec<Option<Verdict>>,
    /// Switches that were right already.
    left_alone: Vec<usize>,
    /// The first recorded action that the model has not come to. It may have a verdict already.
    next: usize,
    /// The recorded text that the model has just typed, and the screen before it.
    typed: Option<(usize, &'p ScreenFrame)>,
    /// The first thing that the model did after the last recorded action.
    more: Option<String>,
}

impl<'p> Comparison<'p> {
    fn model_did(&mut self, done: &'p Done) {
        let recorded = &self.step.recorded;
        let model = wording::told(&done.told(&self.step.instruction));
        self.pass_switches(done);
        if let Some(at) = (self.next..recorded.len()).find(|at| plan::is_done_by(&recorded[*at], done)) {
            self.catch_up(at, &done.on, &model);
            if self.verdicts[at].is_none() {
                self.verdicts[at] = Some(match self.plan(at, &done.on) {
                    Plan::Act => Verdict::Same,
                    plan => verdict(plan, &model),
                });
            }
            return self.go_on_after(at, done);
        }
        if let Some(at) = self.left_alone.iter().position(|at| plan::is_done_by(&recorded[*at], done)) {
            let at = self.left_alone.swap_remove(at);
            self.verdicts[at] = Some(Verdict::Different { model });
            self.typed = None;
            return;
        }
        if touches_nothing(done.action.kind) {
            return;
        }
        if self.next == recorded.len() {
            // If the last one was left to the model, it finishes the step in replay too.
            let is_over = matches!(self.verdicts.last(), Some(Some(Verdict::Same | Verdict::Different { .. })));
            if is_over && self.more.is_none() {
                self.more = Some(model);
            }
            return;
        }
        let was_due = self.verdicts[self.next].is_some();
        if !was_due {
            self.verdicts[self.next] = Some(verdict(self.plan(self.next, &done.on), &model));
        }
        let is_left = matches!(self.verdicts[self.next], Some(Verdict::Left { .. }));
        if is_left && plan::is_alike(&recorded[self.next], done) {
            return self.go_on_after(self.next, done);
        }
        let after = self.next + 1;
        if was_due && after < recorded.len() && self.first_seen[after].is_none() && self.plan(after, &done.on) == Plan::Act {
            self.first_seen[after] = Some(Verdict::Different { model });
        }
        self.typed = None;
    }

    /// Replay goes past a switch that is right already.
    fn pass_switches(&mut self, done: &Done) {
        while let Some(recorded) = self.step.recorded.get(self.next)
            && self.verdicts[self.next].is_none()
            && !plan::is_done_by(recorded, done)
            && self.plan(self.next, &done.on) == Plan::Nothing
        {
            self.leave_alone(self.next);
            self.next += 1;
        }
    }

    /// Judges what the model left out before the recorded action `to`, on the screen `on`.
    fn catch_up(&mut self, to: usize, on: &ScreenFrame, model: &str) {
        let mut is_elsewhere = false;
        for at in self.next..to {
            if self.verdicts[at].is_some() {
                continue;
            }
            // After its own action replay would have seen another screen, which nobody knows.
            if is_elsewhere {
                self.verdicts[at] = Some(verdict(Plan::Left(Rule::Passed), model));
                continue;
            }
            match self.first_seen[at].take() {
                Some(seen) => self.verdicts[at] = Some(seen),
                None => match self.plan(at, on) {
                    Plan::Nothing => self.leave_alone(at),
                    plan => self.verdicts[at] = Some(verdict(plan, model)),
                },
            }
            is_elsewhere = matches!(self.verdicts[at], Some(Verdict::Different { .. }));
        }
    }

    fn leave_alone(&mut self, at: usize) {
        self.verdicts[at] = Some(Verdict::Same);
        self.left_alone.push(at);
    }

    fn go_on_after(&mut self, at: usize, done: &'p Done) {
        self.next = at + 1;
        self.typed = (done.action.kind == Kind::TypeText).then_some((at, &done.on));
    }

    fn plan(&self, at: usize, on: &ScreenFrame) -> Plan {
        let typed_on = self.typed.filter(|(text, _)| text + 1 == at).map(|(_, on)| on);
        plan::plan(&self.step.recorded[at], &self.step.instruction, on, typed_on)
    }
}

/// For an action that the model did not do.
fn verdict(plan: Plan, model: &str) -> Verdict {
    match plan {
        Plan::Act | Plan::Nothing => Verdict::Different { model: model.to_owned() },
        Plan::NotFound => Verdict::NotFound,
        Plan::Left(rule) => Verdict::Left { rule: rule.as_str().to_owned() },
    }
}

/// Whether it leaves every application as it is. That is no other way than what is recorded.
fn touches_nothing(kind: Kind) -> bool {
    matches!(kind, Kind::Move | Kind::Wait | Kind::Annotate | Kind::ClearAnnotations | Kind::SystemNotify | Kind::Watch)
}
