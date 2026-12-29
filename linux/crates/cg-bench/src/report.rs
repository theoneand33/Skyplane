//! From the marks of several runs to a table: how long each part took, and how much of it was
//! Skyplane's own.

use crate::run::Run;
use cg_core::trace::{Mark, Stage};
use serde::{Deserialize, Serialize};
use std::fmt::Write;

/// One part of a request, in milliseconds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Part {
    pub name: String,
    pub total: f64,
    /// What the stand-ins for the model, the application and the desktop took of it.
    pub modelled: f64,
}

/// One run, split into its parts.
#[derive(Debug, Serialize, Deserialize)]
pub struct Measured {
    pub parts: Vec<Part>,
    /// How often the model was asked.
    pub asked: usize,
    /// Whether exactly the right input reached the desktop.
    pub is_right: bool,
    /// See [`Run::typed_over_after`].
    pub typed_over_after: Vec<f64>,
}

impl From<&Run> for Measured {
    fn from(run: &Run) -> Self {
        let asked = run.marks.iter().filter(|mark| mark.stage == Stage::RequestSent).count();
        Self { parts: parts(run), asked, is_right: run.is_right, typed_over_after: run.typed_over_after.clone() }
    }
}

/// The stages on the way to an action. Each part lasts from one to the next that was reached.
const PATH: [(Stage, &str); 7] = [
    (Stage::TranscriptReady, "until the transcript"),
    (Stage::TurnStarted, "until the turn starts"),
    (Stage::PictureEncoded, "look at the screen"),
    (Stage::RequestSent, "ask the model"),
    (Stage::FirstToken, "first token"),
    (Stage::FirstActionParsed, "first action written"),
    (Stage::InputDispatched, "check, aim and act"),
];

/// The parts of a run: up to the first input, and from the first input to the second.
fn parts(run: &Run) -> Vec<Part> {
    let mut marks = run.marks.clone();
    marks.sort_by(|a, b| a.at_ms.total_cmp(&b.at_ms));
    let Some(start) = marks.iter().find(|mark| matches!(mark.stage, Stage::SpeechEnded | Stage::Submitted)) else {
        return Vec::new();
    };
    let start = start.at_ms;
    let modelled = busy(&marks, &run.delays);
    let part = |name: String, from: f64, to: f64| Part { name, total: to - from, modelled: overlap(&modelled, from, to) };
    let mut parts = Vec::new();

    let first = path(&marks, start, 0);
    let mut from = start;
    for (at, name) in &first {
        parts.push(part(format!("1  {name}"), from, *at));
        from = *at;
    }
    let inputs = inputs(&marks);
    if let Some(input) = inputs.first() {
        parts.push(part("1  REQUEST TO FIRST ACTION".into(), start, *input));
    }
    if let (Some(first), Some(second)) = (inputs.first(), inputs.get(1)) {
        let next = |stage: Stage| marks.iter().find(|mark| mark.stage == stage && mark.at_ms > *first).map(|mark| mark.at_ms);
        let mut from = *first;
        if let Some(settled) = next(Stage::ScreenSettled) {
            if let Some(written) = next(Stage::AnswerComplete).filter(|written| *written < settled) {
                parts.push(part("2  act, and the rest of the answer".into(), from, written));
                from = written;
            }
            parts.push(part("2  look at the result".into(), from, settled));
            from = settled;
        }
        for (at, name) in path(&marks, from, 1) {
            parts.push(part(format!("2  {name}"), from, at));
            from = at;
        }
        parts.push(part("2  ACTION TO NEXT ACTION".into(), *first, *second));
    }
    if let Some(at) = run.last_input_at.filter(|at| *at > start) {
        parts.push(part("   UNTIL THE LAST INPUT".into(), start, at));
    }
    if let Some(end) = marks.iter().find(|mark| mark.stage == Stage::TurnEnded) {
        parts.push(part("   WHOLE REQUEST".into(), start, end.at_ms));
    }
    parts
}

/// When the stages after `from` were reached, up to input number `input` or the end of the turn.
fn path(marks: &[Mark], from: f64, input: usize) -> Vec<(f64, &'static str)> {
    let ended = || marks.iter().find(|mark| mark.stage == Stage::TurnEnded).map(|mark| mark.at_ms);
    let Some(end) = inputs(marks).get(input).copied().or_else(ended) else { return Vec::new() };
    let mut reached: Vec<(f64, &'static str)> = Vec::new();
    for (stage, name) in PATH {
        let last = reached.last().map_or(from, |(at, _)| *at);
        let mut of_stage = marks.iter().filter(|mark| {
            // The picture and the outline are made at the same time, and both are needed.
            let is_look = stage == Stage::PictureEncoded && mark.stage == Stage::AccessibilityRead;
            (mark.stage == stage || is_look) && mark.at_ms >= last && mark.at_ms <= end
        });
        let at = if stage == Stage::PictureEncoded {
            // Without a model it ends where the action is judged. Later pictures check the screen.
            let has_seen = |mark: &&Mark| matches!(mark.stage, Stage::RequestSent | Stage::SafetyChecked) && mark.at_ms >= last;
            let until = marks.iter().find(has_seen).map_or(end, |mark| mark.at_ms);
            of_stage.rfind(|mark| mark.at_ms <= until)
        } else {
            of_stage.next()
        };
        if let Some(mark) = at {
            reached.push((if stage == Stage::InputDispatched { end } else { mark.at_ms }, name));
        }
    }
    reached
}

/// When the input of each action began: the first input after a new action was judged.
fn inputs(marks: &[Mark]) -> Vec<f64> {
    let mut judged = false;
    let mut inputs = Vec::new();
    for mark in marks {
        match mark.stage {
            Stage::SafetyChecked => judged = true,
            Stage::InputDispatched if std::mem::take(&mut judged) => inputs.push(mark.at_ms),
            _ => {}
        }
    }
    inputs
}

/// When the model or another stand-in was at work. While Skyplane aims at the first action the
/// rest of the answer is still being written, but nothing waits for that.
fn busy(marks: &[Mark], delays: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut busy = delays.to_vec();
    let mut open: Option<f64> = None;
    let mut dispatched = None;
    for mark in marks {
        match mark.stage {
            Stage::RequestSent => (open, dispatched) = (Some(mark.at_ms), None),
            Stage::FirstActionParsed => busy.extend(open.take().map(|start| (start, mark.at_ms))),
            Stage::InputDispatched if dispatched.is_none() => dispatched = Some(mark.at_ms),
            Stage::AnswerComplete => {
                busy.extend(open.take().or(dispatched).map(|start| (start, mark.at_ms)));
            }
            _ => {}
        }
    }
    busy
}

/// How much of the time between `from` and `to` lies in at least one of `spans`.
fn overlap(spans: &[(f64, f64)], from: f64, to: f64) -> f64 {
    let mut inside: Vec<(f64, f64)> =
        spans.iter().map(|(start, end)| (start.max(from), end.min(to))).filter(|(start, end)| end > start).collect();
    inside.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut sum, mut reached) = (0.0, from);
    for (start, end) in inside {
        sum += (end - start.max(reached)).max(0.0);
        reached = reached.max(end);
    }
    sum
}

/// The value that this share of the values does not exceed.
pub fn percentile(values: &[f64], share: f64) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let rank = (share * sorted.len() as f64).ceil() as usize;
    sorted.get(rank.saturating_sub(1)).copied().unwrap_or(f64::NAN)
}

/// The median and the 90th percentile of every part, over all runs.
pub fn table(runs: &[Measured]) -> String {
    let all = || runs.iter().flat_map(|run| &run.parts);
    let mut names: Vec<&str> = Vec::new();
    for part in all() {
        if !names.contains(&part.name.as_str()) {
            names.push(&part.name);
        }
    }
    // By the order of a request, since a run can lack a part that another has.
    let order = |name: &str| (name.starts_with(' '), name.chars().next(), name.chars().any(char::is_lowercase));
    names.sort_by_key(|name| {
        let (last, step, is_part) = order(name);
        (last, step, !is_part)
    });
    let mut table = format!("  {:<38}{:>9}{:>9}{:>10}{:>9}\n", "part (ms)", "median", "p90", "modelled", "ours");
    for name in names {
        let of = |value: fn(&Part) -> f64| -> Vec<f64> { all().filter(|part| part.name == name).map(value).collect() };
        let totals = of(|part| part.total);
        let _ = writeln!(
            table,
            "  {name:<38}{:>9.0}{:>9.0}{:>10.0}{:>9.0}",
            percentile(&totals, 0.5),
            percentile(&totals, 0.9),
            percentile(&of(|part| part.modelled), 0.5),
            percentile(&of(|part| part.total - part.modelled), 0.5),
        );
    }
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(marks: &[(Stage, f64)], delays: &[(f64, f64)]) -> Run {
        let marks = marks.iter().map(|&(stage, at_ms)| Mark { stage, at_ms, took_ms: None }).collect();
        Run { marks, delays: delays.to_vec(), last_input_at: None, is_right: true, typed_over_after: Vec::new() }
    }

    #[test]
    fn a_request_is_split_into_parts_that_add_up() {
        let marks = [
            (Stage::Submitted, 0.0),
            (Stage::TurnStarted, 120.0),
            (Stage::PictureEncoded, 130.0),
            (Stage::AccessibilityRead, 170.0),
            (Stage::RequestSent, 175.0),
            (Stage::FirstToken, 1_175.0),
            (Stage::FirstActionParsed, 1_575.0),
            (Stage::SafetyChecked, 1_576.0),
            (Stage::PictureEncoded, 1_700.0),
            (Stage::InputDispatched, 2_000.0),
            (Stage::AnswerComplete, 2_100.0),
            (Stage::ScreenSettled, 2_500.0),
            (Stage::TurnEnded, 2_510.0),
        ];
        let parts = parts(&run(&marks, &[(130.0, 170.0), (1_990.0, 2_300.0)]));
        let of = |name: &str| parts.iter().find(|part| part.name.ends_with(name)).map(|part| (part.total, part.modelled));
        assert_eq!(of("until the turn starts"), Some((120.0, 0.0)));
        assert_eq!(of("look at the screen"), Some((50.0, 40.0)));
        assert_eq!(of("first token"), Some((1_000.0, 1_000.0)));
        assert_eq!(of("check, aim and act"), Some((425.0, 10.0)));
        assert_eq!(of("REQUEST TO FIRST ACTION"), Some((2_000.0, 1_450.0)));
        assert_eq!(of("WHOLE REQUEST"), Some((2_510.0, 1_750.0)));
        let sum: f64 = parts.iter().filter(|part| part.name.chars().any(char::is_lowercase)).map(|part| part.total).sum();
        assert_eq!(sum, 2_000.0);
    }

    #[test]
    fn percentiles_are_values_that_occurred() {
        let values: Vec<f64> = (1..=20).map(f64::from).collect();
        assert_eq!((percentile(&values, 0.5), percentile(&values, 0.9)), (10.0, 18.0));
        assert!(percentile(&[], 0.5).is_nan());
    }
}
