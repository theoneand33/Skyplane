//! In a program of its own, since a program has one trace.

use cg_core::trace::{self, Stage};

#[test]
fn stages_are_kept_with_their_times_and_repeats_count_once() {
    trace::collect();
    trace::mark_at(Stage::SpeechEnded, 100.0);
    trace::mark(Stage::TurnStarted);
    let keys = || trace::mark(Stage::InputDispatched);
    keys();
    keys();
    trace::mark_since(Stage::ScreenSettled, 0.0);
    keys();
    let marks = trace::take();
    let stages: Vec<Stage> = marks.iter().map(|mark| mark.stage).collect();
    use Stage::{InputDispatched, ScreenSettled, SpeechEnded, TurnStarted};
    assert_eq!(stages, [SpeechEnded, TurnStarted, InputDispatched, ScreenSettled, InputDispatched]);
    assert_eq!((marks[0].at_ms, marks[0].took_ms), (100.0, None));
    assert_eq!(marks[3].took_ms, Some(marks[3].at_ms), "it began at zero");
    assert!(trace::take().is_empty());

    let table = trace::table(&marks[..1]);
    assert_eq!(table.lines().nth(1).unwrap().split_whitespace().collect::<Vec<_>>(), ["end", "of", "speech", "0.0", "0.0"]);
}
