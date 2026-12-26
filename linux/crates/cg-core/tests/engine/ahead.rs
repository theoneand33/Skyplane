//! What begins before the user has finished speaking.

use crate::support::*;
use cg_core::engine::{Ahead, TurnEnd, TurnResult};
use cg_core::models::*;
use tokio_util::sync::CancellationToken;

fn scene(model: Model) -> Setup {
    world(model).with_apps().config(|config| config.max_questions_ahead = 2)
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
    world.engine.submit_begun(instruction, None, begun).await
}

/// Waits for something that must not come.
async fn a_while() {
    tokio::time::sleep(ms(80)).await;
}

// Opening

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
            world.engine.submit_begun(said, None, begun).await;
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

// Asking

#[tokio::test(start_paused = true)]
async fn the_answer_from_the_pause_is_used() {
    let asked_at_once = scene(witness()).start();
    asked_at_once.engine.submit("summarise the page", None).await;

    let world = scene(witness()).start();
    let ahead = listen(&world);
    ahead.pause("summarise the page");
    until(|| *world.model.completed.lock().unwrap() == 1).await;
    ahead.pause("summarise the page");
    a_while().await;
    assert!(world.desktop.kinds().is_empty(), "the answer waits for the final text");
    assert!(world.memory.recent_tasks(5).unwrap().is_empty(), "nothing is written down either");
    assert_eq!(world.engine.state(), AssistantState::Idle);

    let result = finish(&world, ahead, "summarise the page").await;
    assert_eq!((result.end, world.model.calls(), world.desktop.typed()), (TurnEnd::Succeeded, 1, "KWrite".into()));
    let texts = |world: &World| {
        let history = world.memory.recent_history(world.memory.recent_tasks(1).unwrap()[0].id, 10).unwrap();
        history.into_iter().map(|message| (message.role, message.text)).collect::<Vec<_>>()
    };
    assert_eq!(texts(&world), texts(&asked_at_once));
    let context = |world: &World| {
        let context = world.model.contexts.lock().unwrap()[0].clone();
        let history: Vec<_> = context.recent_history.into_iter().map(|message| message.text).collect();
        (context.user_instruction, context.task_title, history, context.memory_context, context.step_index)
    };
    assert_eq!(context(&world), context(&asked_at_once), "the model is told the same");
}

#[tokio::test(start_paused = true)]
async fn an_answer_that_is_still_being_written_is_held_back_and_then_used() {
    let model = Model::script(vec![done(vec![type_text("a summary")])]).streaming().delay(ms(150));
    let world = scene(model).start();
    let ahead = listen(&world);
    ahead.pause("summarise the page");
    until(|| world.model.calls() == 1).await;
    a_while().await;
    assert!(world.desktop.kinds().is_empty() && world.desktop.log().is_empty(), "{:?}", world.desktop.log());
    finish(&world, ahead, "summarise the page").await;
    assert_eq!((world.desktop.typed(), world.model.calls()), ("a summary".into(), 1));
}

#[tokio::test(start_paused = true)]
async fn an_answer_is_thrown_away_when_the_user_goes_on() {
    let world = scene(witness().delay(ms(100))).start();
    let ahead = listen(&world);
    ahead.pause("summarise the page");
    until(|| world.model.calls() == 1).await;
    ahead.go_on();
    a_while().await;
    a_while().await;
    assert_eq!(*world.model.completed.lock().unwrap(), 0, "the model is stopped");
    finish(&world, ahead, "summarise the page in Spanish").await;
    let contexts = world.model.contexts.lock().unwrap();
    assert_eq!((contexts.len(), contexts[1].user_instruction.as_str()), (2, "summarise the page in Spanish"));
    assert!(contexts[1].memory_context.contains("was not used"), "a tool with one conversation has seen the first answer");
    assert_eq!(contexts[1].recent_history.len(), 1);
}

#[tokio::test(start_paused = true)]
async fn another_final_text_or_none_throws_the_answer_away() {
    let world = scene(witness()).start();
    for (said, calls) in [(Some("summarise the cage"), 2), (None, 3)] {
        let ahead = listen(&world);
        ahead.pause("summarise the page");
        until(|| *world.model.completed.lock().unwrap() == calls - usize::from(said.is_some())).await;
        match said {
            Some(said) => drop(finish(&world, ahead, said).await),
            None => drop(ahead),
        }
        a_while().await;
        assert_eq!((world.model.calls(), world.desktop.typed().as_str()), (calls, "KWrite"));
    }
    assert!(world.memory.notes(None).unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn one_sentence_costs_no_more_than_the_limit() {
    for (limit, sent) in [(2, 2), (0, 0)] {
        let world = scene(witness()).config(|config| config.max_questions_ahead = limit).start();
        let ahead = listen(&world);
        let mut said = "summarise the page".to_owned();
        for word in ["quickly", "now", "please"] {
            ahead.pause(&said);
            a_while().await;
            ahead.go_on();
            said = format!("{said} {word}");
        }
        assert_eq!(world.model.calls(), sent);
        finish(&world, ahead, &said).await;
        assert_eq!((world.model.calls(), world.desktop.typed().as_str()), (sent + 1, "KWrite"));
    }
}

#[tokio::test(start_paused = true)]
async fn the_model_does_not_see_private_screens_ahead() {
    for screen in [
        in_app("KeePassXC", "org.keepassxc.KeePassXC"),
        ScreenFrame { window_title: "Sign in".into(), ..frame(1) },
        ScreenFrame { jpeg: Vec::new().into(), ..frame(1) },
    ] {
        let world = scene(witness()).showing(screen).start();
        let ahead = listen(&world);
        ahead.pause("summarise the page");
        a_while().await;
        assert_eq!(world.model.calls(), 0);
        drop(ahead);
    }
}

#[tokio::test(start_paused = true)]
async fn the_model_is_not_asked_ahead_for_what_needs_no_model_or_is_unfinished() {
    let screen = with_controls(vec![control("push button", "Save", 100.0, 40.0)]);
    for said in ["scroll down", "click Save", "open Notes", "open Firefox and", "write a mail to"] {
        let world = scene(witness()).showing(screen.clone()).start();
        let ahead = listen(&world);
        ahead.pause(said);
        a_while().await;
        assert_eq!((world.model.calls(), world.desktop.kinds().len()), (0, 0), "{said}");
        drop(ahead);
    }
}

#[tokio::test(start_paused = true)]
async fn an_answer_about_another_screen_is_not_used() {
    let world = scene(witness()).start();
    let ahead = listen(&world);
    ahead.pause("summarise the page");
    until(|| *world.model.completed.lock().unwrap() == 1).await;
    world.screen.change(|now| now.frontmost_app = "Okular".into());
    finish(&world, ahead, "summarise the page").await;
    assert_eq!((world.model.calls(), world.desktop.typed().as_str()), (2, "Okular"));
}

#[tokio::test(start_paused = true)]
async fn a_question_that_failed_is_asked_again() {
    let calls = std::sync::atomic::AtomicUsize::new(0);
    let model = Model::answering(move |_| match calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) {
        0 => Err(cg_core::ports::ProviderError::Other("no route".into())),
        _ => Ok(done(vec![type_text("a summary")])),
    });
    let world = scene(model).start();
    let ahead = listen(&world);
    ahead.pause("summarise the page");
    until(|| *world.model.completed.lock().unwrap() == 1).await;
    let result = finish(&world, ahead, "summarise the page").await;
    assert_eq!((result.end, world.model.calls(), world.desktop.typed()), (TurnEnd::Succeeded, 2, "a summary".into()));
}

#[tokio::test(start_paused = true)]
async fn an_answer_about_an_old_picture_is_not_used() {
    let world = scene(witness()).config(|config| config.max_frame_age = ms(200)).start();
    let ahead = listen(&world);
    ahead.pause("summarise the page");
    until(|| *world.model.completed.lock().unwrap() == 1).await;
    tokio::time::sleep(ms(250)).await;
    finish(&world, ahead, "summarise the page").await;
    assert_eq!((world.model.calls(), world.desktop.typed().as_str()), (2, "KWrite"));
}

#[tokio::test(start_paused = true)]
async fn a_pause_after_an_opening_asks_about_what_was_opened() {
    let world = scene(witness()).launch(ms(50)).start();
    let ahead = listen(&world);
    ahead.pause("open Firefox and search for cats");
    until(|| *world.model.completed.lock().unwrap() == 1).await;
    assert_eq!((world.desktop.opened(), world.desktop.typed().as_str()), (vec!["Firefox".into()], ""));
    let result = finish(&world, ahead, "open Firefox and search for cats").await;
    assert_eq!((result.end, result.steps, world.desktop.typed().as_str()), (TurnEnd::Succeeded, 2, "Firefox"));
    let contexts = world.model.contexts.lock().unwrap();
    assert_eq!((contexts.len(), contexts[0].previous_outcomes.len(), contexts[0].step_index), (1, 1, 1));
}

#[tokio::test(start_paused = true)]
async fn an_early_answer_keeps_to_the_safety_rules() {
    let world = scene(Model::script(vec![done(vec![press("q", &[cg_core::key_chord::Modifier::MAIN_NAME])])])).start();
    let ahead = listen(&world);
    ahead.pause("close everything");
    until(|| *world.model.completed.lock().unwrap() == 1).await;
    let begun = ahead.finish("close everything").await;
    let engine = world.engine.clone();
    let turn = tokio::spawn(async move { engine.submit_begun("close everything", None, begun).await });
    let pending = world.confirmation().await;
    assert!(world.desktop.kinds().is_empty());
    world.engine.respond_to_confirmation(&pending.id, false);
    assert_eq!(turn.await.unwrap().end, TurnEnd::Failed);
    assert!(world.desktop.kinds().is_empty());
}
