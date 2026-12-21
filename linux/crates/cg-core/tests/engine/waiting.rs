//! Long operations such as an export: watching them is not a step, but has its own limit.

use crate::support::*;
use cg_core::engine::{STEP_LIMIT_REPLY, STILL_WAITING_REPLY, TurnEnd};
use cg_core::memory::TaskState;
use cg_core::models::{DesktopActionKind as Kind, ModelDecision};

/// Clicks Export, then does `watch` until the screen says it is complete.
fn exporter(watch: fn() -> ModelDecision) -> Model {
    Model::answering(move |context| {
        Ok(match context.frame.ax_summary.as_str() {
            "Export complete" => say("Export finished.", done(vec![])),
            exporting if exporting.starts_with("Exporting") => watch(),
            _ => check(vec![click(600.0, 400.0)]),
        })
    })
}

#[tokio::test]
async fn waiting_goes_on_until_the_export_is_complete() {
    let waits = std::sync::atomic::AtomicUsize::new(0);
    let (world, result) = world(exporter(|| check(vec![wait(5)])))
        .max_steps(4)
        .on_action(move |action, screen| {
            let complete = action.kind == Kind::Wait && waits.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 5;
            screen.ax_summary = if complete { "Export complete" } else { "Exporting" }.into();
        })
        .run("Export the video")
        .await;
    assert_eq!((result.end, result.reply.as_str(), result.steps), (TurnEnd::Succeeded, "Export finished.", 8));
    assert_eq!((world.desktop.count(Kind::Click), world.desktop.count(Kind::Wait)), (1, 6));
}

#[tokio::test]
async fn visible_progress_keeps_the_turn_looking() {
    let model = exporter(|| check(vec![]));
    let world = world(model).max_steps(4).on_action(|_, screen| screen.ax_summary = "Exporting 0".into()).start();
    let turn = world.submit("Export the video");
    for percent in 1..=8 {
        let looks = world.model.calls();
        until(|| world.model.calls() > looks || turn.is_finished()).await;
        world
            .screen
            .change(|now| now.ax_summary = if percent == 8 { "Export complete".into() } else { format!("Exporting {percent}") });
    }
    let result = turn.await.unwrap();
    assert_eq!((result.end, result.reply.as_str()), (TurnEnd::Succeeded, "Export finished."));
    assert!(result.steps > 4, "{}", result.steps);
}

#[tokio::test]
async fn looking_at_a_still_screen_ends_after_two_rounds() {
    for done in [false, true] {
        let (_, result) = world(Model::script(vec![ModelDecision { done, ..check(vec![]) }])).run("Is it ready?").await;
        assert_eq!((result.end, result.steps), (TurnEnd::Failed, 2));
        assert_eq!(result.reply, "Could not verify the task in this turn.");
    }
}

#[tokio::test]
async fn one_more_look_may_settle_it() {
    let (_, result) = world(Model::script(vec![check(vec![]), say("Ready", done(vec![]))])).run("Wait until ready").await;
    assert_eq!((result.end, result.reply.as_str(), result.steps), (TurnEnd::Succeeded, "Ready", 2));
}

#[tokio::test]
async fn an_export_that_outlasts_the_turn_can_be_continued() {
    let world = world(exporter(|| check(vec![wait(40)])))
        .config(|c| c.max_wait = ms(200))
        .on_action(|_, screen| screen.ax_summary = "Exporting".into())
        .start();
    let first = world.engine.submit("Export the video", None).await;
    assert_eq!((first.end, first.reply.as_str()), (TurnEnd::Failed, STILL_WAITING_REPLY));
    assert_eq!(world.task_state(&first), TaskState::Active);

    world.screen.change(|now| now.ax_summary = "Export complete".into());
    let second = world.engine.submit("continue", None).await;
    assert_eq!((second.end, second.task_id), (TurnEnd::Succeeded, first.task_id));
    assert_eq!(world.desktop.count(Kind::Click), 1);
}

#[tokio::test]
async fn a_wait_between_scrolls_does_not_make_the_scroll_new() {
    let model = Model::script(vec![check(vec![scroll()]), check(vec![wait(1)]), check(vec![scroll()])]);
    let (world, result) = world(model).run("Scroll to the bottom").await;
    assert_eq!((result.end, world.desktop.count(Kind::Scroll)), (TurnEnd::Failed, 1));
}

#[tokio::test]
async fn a_wait_after_finish_never_runs_and_is_a_step() {
    let (world, result) = world(Model::script(vec![check(vec![finish(), wait(1)])])).max_steps(3).run("Export").await;
    assert_eq!((result.steps, result.reply.as_str()), (3, STEP_LIMIT_REPLY));
    assert!(world.desktop.kinds().is_empty());
}

#[tokio::test]
async fn waits_are_cut_to_the_time_left_and_prove_nothing() {
    for decision in [check(vec![wait(2_000), wait(2_000)]), say("Done.", done(vec![wait(2_000)]))] {
        let spoken = usize::from(!decision.spoken_reply.is_empty());
        let (world, result) = world(Model::script(vec![decision])).config(|c| c.max_wait = ms(100)).run("Wait").await;
        assert_eq!((result.end, result.reply.as_str()), (TurnEnd::Failed, STILL_WAITING_REPLY));
        let executed = world.desktop.executed.lock().unwrap();
        assert!(matches!(executed.as_slice(), [(wait, _)] if wait.duration_ms.unwrap() <= 100), "{executed:?}");
        assert_eq!(world.model.calls(), 2, "one more look at the final screen");
        let said = world.memory.recent_history(result.task_id, 10).unwrap();
        assert_eq!(said.iter().filter(|line| line.role == "assistant").count(), spoken, "a refused decision is not spoken");
    }
}

#[tokio::test]
async fn a_streamed_wait_does_not_let_the_next_click_through() {
    let model = Model::script(vec![check(vec![wait(1)]), done(vec![wait(1), click(300.0, 300.0)])]);
    let (world, result) = world(model.streaming()).max_steps(1).run("Wait, then click").await;
    assert_eq!(result.end, TurnEnd::Failed);
    assert_eq!(world.desktop.kinds(), [Kind::Wait, Kind::Wait]);
}
