//! When each stage of a request happened, to find out where its time goes.
//!
//! Off by default, and then a mark costs one read of a flag. `SKYPLANE_DESKTOP_TRACE=1` prints the stages of
//! each request on standard error when it ends. A trace holds stage names and times, and nothing of
//! what was said, shown or done.

use crate::clock::monotonic_ms;
use std::fmt::Write;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Mutex, MutexGuard, Once, PoisonError};

/// Turns the printing on.
pub const VARIABLE: &str = "SKYPLANE_DESKTOP_TRACE";
/// A request that never ends must not fill the memory.
const MAX_MARKS: usize = 4_096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Stage {
    /// The user stopped speaking.
    SpeechEnded,
    /// The user pressed Enter.
    Submitted,
    TranscriptReady,
    /// The engine has the instruction.
    TurnStarted,
    /// A picture of the screen arrived. Took: the wait for it.
    ScreenCaptured,
    PictureEncoded,
    AccessibilityRead,
    RequestSent,
    FirstToken,
    /// The first action is complete while the model may still be writing.
    FirstActionParsed,
    AnswerComplete,
    SafetyChecked,
    /// The first event of an action reached the desktop.
    InputDispatched,
    /// The action's result can be looked at. Took: the wait since the action ended.
    ScreenSettled,
    /// The answer in words is on its way to the screen. There is no speech output.
    ReplyShown,
    BarRepainted,
    TurnEnded,
}

impl Stage {
    pub fn name(self) -> &'static str {
        match self {
            Self::SpeechEnded => "end of speech",
            Self::Submitted => "Enter",
            Self::TranscriptReady => "transcript ready",
            Self::TurnStarted => "turn started",
            Self::ScreenCaptured => "screen captured",
            Self::PictureEncoded => "picture encoded",
            Self::AccessibilityRead => "accessibility read",
            Self::RequestSent => "model request sent",
            Self::FirstToken => "first token",
            Self::FirstActionParsed => "first action parsed",
            Self::AnswerComplete => "answer complete",
            Self::SafetyChecked => "safety check done",
            Self::InputDispatched => "input dispatched",
            Self::ScreenSettled => "screen settled",
            Self::ReplyShown => "reply shown",
            Self::BarRepainted => "bar repaint",
            Self::TurnEnded => "turn ended",
        }
    }

    fn begins_request(self) -> bool {
        matches!(self, Self::SpeechEnded | Self::Submitted)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mark {
    pub stage: Stage,
    /// When it was reached, on [`monotonic_ms`].
    pub at_ms: f64,
    /// How long it took, where that is known.
    pub took_ms: Option<f64>,
}

const UNSET: u8 = 0;
const OFF: u8 = 1;
const PRINT: u8 = 2;
const COLLECT: u8 = 3;

static MODE: AtomicU8 = AtomicU8::new(UNSET);
static MARKS: Mutex<Vec<Mark>> = Mutex::new(Vec::new());

fn mode() -> u8 {
    static READ: Once = Once::new();
    match MODE.load(Ordering::Relaxed) {
        UNSET => {
            READ.call_once(|| {
                let on = std::env::var_os(VARIABLE).is_some_and(|value| !value.is_empty() && value != "0");
                // `collect` may have been first.
                let _ = MODE.compare_exchange(UNSET, if on { PRINT } else { OFF }, Ordering::Relaxed, Ordering::Relaxed);
            });
            MODE.load(Ordering::Relaxed)
        }
        mode => mode,
    }
}

fn marks() -> MutexGuard<'static, Vec<Mark>> {
    MARKS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Keeps the marks for [`take`] instead of printing them. For benchmarks.
pub fn collect() {
    MODE.store(COLLECT, Ordering::Relaxed);
}

/// The marks since the last call, in the order they were made.
pub fn take() -> Vec<Mark> {
    std::mem::take(&mut *marks())
}

/// Notes that `stage` is reached now.
pub fn mark(stage: Stage) {
    if mode() != OFF {
        add(Mark { stage, at_ms: monotonic_ms(), took_ms: None });
    }
}

/// Notes that `stage` was reached at a time on [`monotonic_ms`].
pub fn mark_at(stage: Stage, at_ms: f64) {
    if mode() != OFF {
        add(Mark { stage, at_ms, took_ms: None });
    }
}

/// Notes that `stage` is reached now and was begun at `since_ms`.
pub fn mark_since(stage: Stage, since_ms: f64) {
    if mode() != OFF {
        let at_ms = monotonic_ms();
        add(Mark { stage, at_ms, took_ms: Some(at_ms - since_ms) });
    }
}

fn add(mark: Mark) {
    let mut marks = marks();
    if mode() == PRINT && mark.stage.begins_request() {
        // What is left are looks in the background and repaints between two requests.
        marks.clear();
    }
    // The keys of one typed text and the frames of one animation are one stage.
    let goes_on = matches!(mark.stage, Stage::InputDispatched | Stage::BarRepainted);
    if marks.len() >= MAX_MARKS || (goes_on && marks.last().is_some_and(|last| last.stage == mark.stage)) {
        return;
    }
    marks.push(mark);
    if mode() == PRINT && mark.stage == Stage::TurnEnded {
        let table = table(&marks);
        marks.clear();
        drop(marks);
        // Nobody may be reading it, and that must not end the request.
        let _ = std::io::Write::write_all(&mut std::io::stderr(), table.as_bytes());
    }
}

/// One line per mark: the time since the first one, the time since the one before, and how long the
/// stage took by itself.
pub fn table(marks: &[Mark]) -> String {
    let mut sorted = marks.to_vec();
    sorted.sort_by(|a, b| a.at_ms.total_cmp(&b.at_ms));
    let Some(first) = sorted.first() else { return String::new() };
    let (start, mut before) = (first.at_ms, first.at_ms);
    let mut table = format!("{:<22}{:>10}{:>10}{:>10}\n", "stage (ms)", "at", "since", "took");
    for mark in &sorted {
        let took = mark.took_ms.map_or_else(String::new, |took| format!("{took:.1}"));
        // Writing to a string cannot fail.
        let _ = writeln!(table, "{:<22}{:>10.1}{:>10.1}{took:>10}", mark.stage.name(), mark.at_ms - start, mark.at_ms - before);
        before = mark.at_ms;
    }
    table.push('\n');
    table
}
