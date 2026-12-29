//! What the user can read afterwards about what was done.

use crate::support::*;
use cg_core::engine::TurnEnd;
use cg_core::key_chord::Modifier;
use cg_core::models::{ActionOutcome, AssistantState, DesktopAction, DesktopActionKind as Kind, ScreenFrame};

/// The history, oldest first, as "what | where | why not".
fn log(world: &World) -> Vec<String> {
    let entries = world.memory.action_log().unwrap().into_iter().rev();
    entries.map(|entry| [entry.text, entry.app, entry.problem.unwrap_or_default()].join(" | ")).collect()
}

fn named(action: DesktopAction, reason: &str) -> DesktopAction {
    DesktopAction { reason: reason.into(), ..action }
}

#[tokio::test(start_paused = true)]
async fn each_action_is_listed_by_what_it_touched() {
    let steps = [
        named(click(520.0, 110.0), "Start the search"),
        named(click(900.0, 700.0), "Open the first result"),
        type_text("two\nlines"),
        press("s", &[Modifier::MAIN_NAME]),
        open_app("Notes"),
    ];
    let mut answers: Vec<_> = steps.into_iter().map(|step| check(vec![step])).collect();
    answers.push(done(vec![wait(10)]));
    let (world, result) = world(Model::script(answers)).showing(form(search())).run("Look it up").await;
    assert_eq!(result.end, TurnEnd::Succeeded, "{result:?}");
    let save = if cfg!(target_os = "macos") { "Pressed Meta+S | KWrite | " } else { "Pressed Ctrl+S | KWrite | " };
    let expected = [
        "Clicked “Go” | KWrite | ",
        "Clicked: Open the first result | KWrite | ",
        "Typed “two lines” | KWrite | ",
        save,
        "Opened Notes |  | ",
    ];
    assert_eq!(log(&world), expected);
}

fn search() -> Option<cg_core::models::Field> {
    field("search", 100.0, 100.0)
}

#[tokio::test(start_paused = true)]
async fn what_is_typed_on_a_private_screen_is_not_kept() {
    let sign_in = ScreenFrame { window_title: "Sign in".into(), ..frame(1) };
    let steps = vec![check(vec![type_text("hunter2")]), check(vec![press("7", &[])]), done(vec![press("Enter", &[])])];
    let (world, _) = world(Model::script(steps)).showing(sign_in).run("Sign me in").await;
    let log = log(&world);
    assert_eq!(world.desktop.typed(), "hunter2");
    assert!(log[0].starts_with("Typed 7 characters, not kept") && log[1].starts_with("Pressed a key, not kept"), "{log:?}");
    assert_eq!(log[2], "Pressed Return | KWrite | ");
}

#[tokio::test(start_paused = true)]
async fn neither_a_keypad_nor_a_failure_gives_away_a_code() {
    let keypad = with_controls(vec![control("push button", "7", 100.0, 100.0), control("push button", "2 ABC", 300.0, 100.0)]);
    let keypad = ScreenFrame { window_title: "Enter PIN".into(), ..keypad };
    let unnamed = named(click(900.0, 700.0), "Press the 4 key");
    let steps = vec![check(vec![click(120.0, 110.0)]), check(vec![unnamed]), done(vec![click(320.0, 110.0)])];
    let (entered, _) = world(Model::script(steps)).showing(keypad.clone()).run("Enter my code").await;
    let expected = [
        "Clicked something, not kept because the screen looked private | KWrite | ",
        "Clicked | KWrite | ",
        "Clicked something, not kept because the screen looked private | KWrite | ",
    ];
    assert_eq!(log(&entered), expected);

    let model = Model::script(vec![done(vec![type_text("7")])]);
    let failing = world(model).showing(keypad).outcome(|action| Ok(ActionOutcome::failure(action, "No key types 7")));
    let (failed, _) = failing.run("Enter my code").await;
    assert!(matches!(&log(&failed)[..], [only] if only.ends_with("| Failed, but it may have happened")), "{:?}", log(&failed));
}

#[tokio::test(start_paused = true)]
async fn an_action_that_was_not_allowed_or_failed_says_so() {
    let quit = || Model::script(vec![done(vec![press("q", &[Modifier::MAIN_NAME])])]);
    let denied = world(quit()).start();
    let turn = denied.submit("Quit");
    denied.engine.respond_to_confirmation(&denied.confirmation().await.id, false);
    turn.await.unwrap();
    assert!(matches!(&log(&denied)[..], [only] if only.starts_with("Press ") && only.ends_with("| You did not allow it")));

    let stopped = world(quit()).start();
    let turn = stopped.submit("Quit");
    stopped.confirmation().await;
    stopped.engine.interrupt("Stop").await;
    turn.await.unwrap();
    assert!(matches!(&log(&stopped)[..], [only] if only.ends_with("| You did not allow it")), "{:?}", log(&stopped));

    let keys = ScreenFrame { frontmost_app: "KeePassXC".into(), frontmost_app_id: "org.keepassxc.KeePassXC".into(), ..frame(1) };
    let (blocked, _) = world(Model::script(vec![done(vec![click(10.0, 10.0)])])).showing(keys).run("Open it").await;
    assert!(matches!(&log(&blocked)[..], [only] if only.starts_with("Click | KeePassXC | Blocked: ")), "{:?}", log(&blocked));

    let model = Model::script(vec![done(vec![click(10.0, 10.0)])]);
    let (failed, _) = world(model).outcome(|action| Ok(ActionOutcome::failure(action, "No answer"))).run("Open it").await;
    assert_eq!(log(&failed), ["Click | KWrite | Failed, but it may have happened: No answer"]);
}

#[tokio::test(start_paused = true)]
async fn an_action_that_was_stopped_is_listed_as_uncertain() {
    let world = world(Model::script(vec![done(vec![open_app("Notes")])])).launch(ms(5_000)).start();
    let turn = world.submit("Write a note");
    until(|| world.desktop.count(Kind::OpenApp) == 1).await;
    world.engine.interrupt("Stop").await;
    turn.await.unwrap();
    assert_eq!(log(&world), ["Open Notes |  | Stopped, so it may not have happened"]);

    // Interrupt the pointer on its way to the click. The default zero-duration glide can finish between polls.
    let world = crate::support::world(Model::script(vec![done(vec![click(10.0, 10.0)])])).glide(Some(ms(2_000))).start();
    let turn = world.submit("Click it");
    until(|| matches!(world.engine.state(), AssistantState::Acting { .. })).await;
    world.engine.interrupt("Stop").await;
    turn.await.unwrap();
    assert_eq!((world.desktop.count(Kind::Click), log(&world).len()), (0, 1), "{:?}", log(&world));
    assert!(log(&world)[0].ends_with("| Stopped, so it may not have happened"), "{:?}", log(&world));
}

#[tokio::test]
async fn an_application_that_did_not_open_is_not_said_to_have_opened_perhaps() {
    let model = Model::script(vec![
        done(vec![open_app("Notes")]),
        say("There is no such app.", cg_core::models::ModelDecision::default()),
    ]);
    let (world, _) = world(model).outcome(|action| Ok(ActionOutcome::failure(action, "Not found"))).run("Do it").await;
    assert!(matches!(&log(&world)[..], [only] if only.ends_with("| Failed: Not found")), "{:?}", log(&world));
}
