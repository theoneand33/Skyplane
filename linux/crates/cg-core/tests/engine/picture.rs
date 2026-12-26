//! When the model gets a picture of the screen, which costs it time.

use crate::support::*;
use cg_core::engine::TurnEnd;
use cg_core::models::{DesktopAction, DesktopActionKind as Kind, MAX_SUMMARY_CHARS, ModelDecision, ScreenFrame};

fn described() -> ScreenFrame {
    ScreenFrame { is_described: true, ..form(None) }
}

type Effect = fn(&DesktopAction, &mut ScreenFrame);

/// Whether each question had a picture, if these are the answers.
async fn seen(screen: ScreenFrame, answers: Vec<ModelDecision>, effect: Effect) -> (Vec<bool>, World) {
    let (world, result) = world(Model::script(answers)).showing(screen).on_action(effect).run("Do it").await;
    assert_eq!(result.end, TurnEnd::Succeeded);
    let seen = world.model.contexts.lock().unwrap().iter().map(|context| !context.picture().is_empty()).collect();
    (seen, world)
}

#[tokio::test(start_paused = true)]
async fn a_window_that_is_described_needs_no_picture() {
    let answers = || vec![check(vec![click(140.0, 112.0)]), done(vec![])];
    let opens: Effect = |_, screen| screen.ax_summary.push_str("\n[1] dialog \"Search\"");
    let nothing: Effect = |_, _| {};
    assert_eq!(seen(described(), answers(), opens).await.0, [false, false]);
    assert_eq!(seen(described(), answers(), nothing).await.0, [false, true], "the summary does not tell what the click did");
    assert_eq!(seen(form(None), answers(), opens).await.0, [true, true]);
    let long = ScreenFrame { ax_summary: "a".repeat(MAX_SUMMARY_CHARS + 1), ..described() };
    assert_eq!(seen(long, answers(), opens).await.0, [true, true], "the model gets only a part of the summary");
}

#[tokio::test(start_paused = true)]
async fn the_model_can_ask_for_the_picture() {
    let blind = ModelDecision { needs_picture: true, ..ModelDecision::default() };
    let (seen, world) = seen(described(), vec![blind, done(vec![click(140.0, 112.0)])], |_, _| {}).await;
    assert_eq!((seen, world.desktop.kinds()), (vec![false, true], vec![Kind::Click]));
}
