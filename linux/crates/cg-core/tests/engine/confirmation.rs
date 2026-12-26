use crate::support::*;
use cg_core::engine::TurnEnd;
use cg_core::key_chord::Modifier;
use cg_core::models::{AssistantState, ConfirmationSubject, TurnEvent};

fn trash() -> Model {
    Model::script(vec![done(vec![press("delete", &[Modifier::MAIN_NAME])]), done(vec![])])
}

fn in_dolphin(model: Model) -> World {
    world(model).showing(in_app("Dolphin", "org.kde.dolphin")).start()
}

#[tokio::test(start_paused = true)]
async fn a_denied_action_never_runs() {
    let world = in_dolphin(trash());
    let turn = world.submit("Delete this file");
    let pending = world.confirmation().await;
    assert!(matches!(&pending.subject, ConfirmationSubject::Action { target_app, .. } if target_app == "Dolphin"));
    world.engine.respond_to_confirmation(&pending.id, false);
    let result = turn.await.unwrap();
    assert_eq!((result.end, result.reply.as_str()), (TurnEnd::Failed, "Action denied."));
    assert_eq!(result.outcomes[0].detail, "Denied by user");
    assert!(world.desktop.kinds().is_empty());
}

#[tokio::test(start_paused = true)]
async fn an_answer_given_as_soon_as_it_is_asked_for_counts() {
    let world = in_dolphin(trash());
    let mut events = world.engine.subscribe();
    let engine = world.engine.clone();
    tokio::spawn(async move {
        while let Some(event) = events.recv().await {
            if let TurnEvent::ConfirmationRequired(pending) = event {
                engine.respond_to_confirmation(&pending.id, true);
            }
        }
    });
    assert_eq!(world.engine.submit("Delete this file", None).await.end, TurnEnd::Succeeded);
    assert_eq!(world.desktop.kinds().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn an_answer_after_the_interruption_is_ignored() {
    let world = in_dolphin(trash());
    let turn = world.submit("Delete this file");
    let pending = world.confirmation().await;
    world.engine.interrupt("Changed my mind").await;
    world.engine.respond_to_confirmation(&pending.id, true);
    assert_eq!(turn.await.unwrap().end, TurnEnd::Cancelled);
    assert!(world.desktop.kinds().is_empty());
}

#[tokio::test(start_paused = true)]
async fn an_answer_only_counts_for_the_action_it_was_given_for() {
    let world = in_dolphin(Model::script(vec![done(vec![press("delete", &[Modifier::MAIN_NAME])])]));
    world.engine.respond_to_confirmation("stray", true);
    let first_turn = world.submit("Delete file 1");
    let first = world.confirmation().await;
    world.engine.respond_to_confirmation("another", true);
    world.engine.interrupt("Next").await;
    assert_eq!(first_turn.await.unwrap().end, TurnEnd::Cancelled);

    let second_turn = world.submit("Delete file 2");
    let second = world.confirmation().await;
    assert_ne!(first.id, second.id);
    world.engine.respond_to_confirmation(&first.id, true);
    tokio::time::sleep(ms(20)).await;
    assert_eq!(world.engine.state(), AssistantState::AwaitingConfirmation(second.clone()));
    world.engine.respond_to_confirmation(&second.id, false);
    assert_eq!(second_turn.await.unwrap().end, TurnEnd::Failed);
    assert!(world.desktop.kinds().is_empty());
}

#[tokio::test(start_paused = true)]
async fn an_approval_that_took_long_counts_although_the_picture_differs_a_little() {
    for (hash, ax_summary, steps, done) in [(0b1111, "", 1, 1), (!0, "", 2, 0), (0, "[0] Button \"Cancel\"", 2, 0)] {
        let world = in_dolphin(trash());
        let old = || Ok(aged(12_000.0, in_app("Dolphin", "org.kde.dolphin")));
        world.screen.latest.lock().unwrap().push_back(old());
        world.screen.fresh.lock().unwrap().push_back(old());
        let turn = world.submit("Delete this file");
        let pending = world.confirmation().await;
        world.screen.change(|now| {
            now.perceptual_hash = hash;
            if !ax_summary.is_empty() {
                now.ax_summary = ax_summary.into();
            }
        });
        world.engine.respond_to_confirmation(&pending.id, true);
        let result = turn.await.unwrap();
        assert_eq!((result.steps, world.desktop.kinds().len()), (steps, done), "{hash:b} {ax_summary}");
    }
}

#[tokio::test(start_paused = true)]
async fn an_approval_does_not_carry_over_to_a_changed_screen() {
    let world = in_dolphin(trash());
    let turn = world.submit("Delete this file");
    let pending = world.confirmation().await;
    world.screen.change(|now| now.window_title = "Another folder".into());
    world.engine.respond_to_confirmation(&pending.id, true);
    let result = turn.await.unwrap();
    assert_eq!((result.end, result.steps), (TurnEnd::Succeeded, 2));
    assert!(world.desktop.kinds().is_empty());
    assert_eq!(world.engine.metrics().stale_frame_rejections, 1);
}
