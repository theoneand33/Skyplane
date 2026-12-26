//! What begins before the user has finished speaking.

use crate::support::*;
use cg_core::engine::{Ahead, TurnEnd, TurnResult};
use cg_core::models::*;
use tokio_util::sync::CancellationToken;

fn scene(model: Model) -> Setup {
    world(model).with_apps()
}

/// Types which application it sees.
fn witness() -> Model {
    Model::answering(|context| Ok(done(vec![type_text(&context.frame.frontmost_app)])))
}

fn listen(world: &World) -> Ahead {
    let settled = CancellationToken::new();
    settled.cancel();
    world.engine.listen_ahead(settled, CancellationToken::new().drop_guard())
}

async fn finish(world: &World, ahead: Ahead, instruction: &str) -> TurnResult {
    let begun = ahead.finish(instruction).await;
    world.engine.submit_begun(instruction, begun).await
}

/// Waits for something that must not come.
async fn a_while() {
    tokio::time::sleep(ms(80)).await;
}

#[tokio::test(start_paused = true)]
async fn an_application_opens_while_the_user_goes_on() {
    let world = scene(witness()).start();
    let ahead = listen(&world);
    ahead.hear("open Firefox and");
    a_while().await;
    assert!(world.desktop.opened().is_empty(), "this can still become “and paste this”");
    ahead.hear("open Firefox and search for");
    until(|| world.desktop.opened() == ["Firefox"]).await;
    ahead.hear("open Firefox and search for cats");

    let result = finish(&world, ahead, "open Firefox and search for cats").await;
    assert_eq!((result.end, result.steps), (TurnEnd::Succeeded, 2));
    assert_eq!((world.desktop.opened(), world.desktop.typed()), (vec!["Firefox".into()], "Firefox".into()), "it opens once");
    assert!(world.desktop.went_back().is_empty());
    let contexts = world.model.contexts.lock().unwrap();
    assert_eq!((contexts.len(), contexts[0].previous_outcomes.len(), contexts[0].step_index), (1, 1, 1));
}

#[tokio::test(start_paused = true)]
async fn an_article_does_not_bring_the_window_back() {
    for said in ["open Firefox and search for the weather", "abre Firefox y busca el tiempo"] {
        let world = scene(witness()).start();
        let ahead = listen(&world);
        // The words come one by one, and each beginning is heard.
        for (at, _) in said.match_indices(' ') {
            ahead.hear(&said[..at]);
        }
        until(|| world.desktop.opened() == ["Firefox"]).await;
        let result = finish(&world, ahead, said).await;
        assert_eq!((result.end, world.desktop.typed()), (TurnEnd::Succeeded, "Firefox".into()), "{said}");
        assert_eq!((world.desktop.opened().len(), world.desktop.went_back().len()), (1, 0), "{said}");
    }
}

#[tokio::test(start_paused = true)]
async fn an_application_that_is_still_starting_is_waited_for() {
    let world = scene(witness()).launch(ms(100)).start();
    let ahead = listen(&world);
    ahead.hear("open Firefox and search for");
    until(|| world.desktop.opened().len() == 1).await;
    let result = finish(&world, ahead, "open Firefox and search for cats").await;
    assert_eq!((result.end, world.desktop.typed(), world.desktop.opened().len()), (TurnEnd::Succeeded, "Firefox".into(), 1));
}

#[tokio::test(start_paused = true)]
async fn a_sentence_that_breaks_off_keeps_what_was_clear() {
    let world = scene(Model::script(vec![done(vec![])])).start();
    let ahead = listen(&world);
    ahead.hear("open Firefox and search for");
    until(|| world.desktop.opened().len() == 1).await;
    finish(&world, ahead, "open Firefox and search for").await;
    assert_eq!((world.desktop.opened().len(), world.desktop.went_back().len()), (1, 0));
}

#[tokio::test(start_paused = true)]
async fn the_window_comes_back_when_the_final_text_asks_for_something_else() {
    for said in [
        "open Firefox and search for this",
        "open Firefox and search for cats, no, don't",
        "open Firefox and search for the title of the document",
        "never mind",
    ] {
        for launch in [0, 5_000] {
            let world = scene(witness()).launch(ms(launch)).start();
            let ahead = listen(&world);
            ahead.hear("open Firefox and search for");
            until(|| world.desktop.opened().len() == 1).await;
            // The picture of a moment ago, which the stream still has.
            let before = ScreenFrame { frontmost_app: "Firefox".into(), ..frame(1) };
            let begun = ahead.finish(said).await;
            assert_eq!(world.desktop.went_back(), ["KWrite"], "{said}");
            world.screen.latest.lock().unwrap().push_back(Ok(before));
            world.engine.submit_begun(said, begun).await;
            assert_eq!(world.desktop.typed(), "KWrite", "the model sees the window that “this” is in: {said}");
            assert_eq!(world.model.contexts.lock().unwrap()[0].previous_outcomes.len(), 0, "{said}");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn another_application_takes_its_place() {
    let world = scene(witness()).start();
    let ahead = listen(&world);
    ahead.hear("open Firefox and search for");
    until(|| world.desktop.opened().len() == 1).await;
    ahead.hear("open Notes and search for");
    a_while().await;
    assert_eq!(world.desktop.opened(), ["Firefox"], "one is enough for one sentence");
    finish(&world, ahead, "open Notes and search for cats").await;
    assert_eq!(
        (world.desktop.opened(), world.desktop.went_back()),
        (vec!["Firefox".into(), "Notes".into()], vec!["KWrite".into()])
    );
    let listed = world.memory.action_log().unwrap();
    assert!(listed.iter().any(|entry| entry.text == "Went back from Firefox, which you did not ask for"), "{listed:?}");
}

#[tokio::test(start_paused = true)]
async fn everything_is_undone_when_nobody_waits_for_the_final_text() {
    for asks_to_finish in [false, true] {
        let world = scene(witness()).launch(ms(50)).start();
        let ahead = listen(&world);
        ahead.hear("open Firefox and search for");
        until(|| world.desktop.opened().len() == 1).await;
        if asks_to_finish {
            let finish = ahead.finish("open Firefox and search for cats");
            tokio::select! {
                biased;
                _ = finish => panic!("it answers at once"),
                () = std::future::ready(()) => {}
            }
        } else {
            drop(ahead);
        }
        until(|| world.desktop.went_back().len() == 1).await;
        assert_eq!(world.model.calls(), 0);
    }
}

#[tokio::test(start_paused = true)]
async fn nothing_opens_early_unless_it_is_certain_and_can_be_undone() {
    let nowhere = || in_app("", "");
    for (said, front) in [
        ("open Notes", frame(1)),
        ("open Notes and paste this", frame(1)),
        ("open Writer and search for", frame(1)),
        ("open Photoshop and search for", frame(1)),
        ("open KeePass and search for", frame(1)),
        ("scroll down and search for", frame(1)),
        ("open Firefox and search for", nowhere()),
    ] {
        let world = scene(witness()).showing(front).start();
        let ahead = listen(&world);
        ahead.hear(said);
        a_while().await;
        drop(ahead);
        assert_eq!((world.desktop.opened(), world.desktop.went_back()), (vec![], vec![]), "{said}");
    }
}

#[tokio::test(start_paused = true)]
async fn nothing_opens_early_while_the_user_moves_the_mouse() {
    let world = scene(witness()).start();
    world.engine.notify_user_input(false).await;
    let ahead = listen(&world);
    ahead.hear("open Firefox and search for");
    a_while().await;
    assert!(world.desktop.opened().is_empty());
}

#[tokio::test(start_paused = true)]
async fn nothing_opens_before_the_work_before_it_is_over() {
    let world = scene(witness()).start();
    let (settled, done) = (CancellationToken::new(), CancellationToken::new());
    let ahead = world.engine.listen_ahead(settled.clone(), done.clone().drop_guard());
    ahead.hear("open Firefox and search for");
    a_while().await;
    assert!(world.desktop.opened().is_empty());
    settled.cancel();
    until(|| world.desktop.opened().len() == 1).await;
    drop(ahead);
    done.cancelled().await;
    assert_eq!(world.desktop.went_back().len(), 1, "it is undone by the time the next one begins");
}
