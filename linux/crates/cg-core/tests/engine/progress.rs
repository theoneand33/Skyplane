//! Going on with an instruction that was cut off.

use crate::support::*;
use cg_core::engine::{CONTINUE, TurnEnd, TurnResult};
use cg_core::key_chord::Modifier;
use cg_core::memory::TaskState;
use cg_core::models::{ActionOutcome, DesktopAction, DesktopActionKind as Kind, Field, ModelDecision};
use cg_core::ports::ProviderError;
use std::sync::atomic::Ordering;

fn named(action: DesktopAction, reason: &str) -> DesktopAction {
    DesktopAction { reason: reason.into(), ..action }
}

/// Clicks two different places, and then waits until it is stopped. Asked to go on, it is done.
fn form() -> Model {
    Model::answering(|context| {
        Ok(match (context.user_instruction.as_str(), context.step_index) {
            ("Fill in the form", 0) => check(vec![named(click(10.0, 10.0), "Tick the terms")]),
            ("Fill in the form", 1) => check(vec![named(click(300.0, 300.0), "Choose a country")]),
            ("Fill in the form", _) => check(vec![wait(5_000)]),
            _ => done(vec![]),
        })
    })
}

async fn cut_off(world: &World) -> TurnResult {
    let turn = world.submit("Fill in the form");
    until(|| world.desktop.count(Kind::Wait) == 1).await;
    world.engine.notify_user_input(false).await;
    turn.await.unwrap()
}

fn unreachable_model() -> World {
    world(Model::answering(|_| Err(ProviderError::Other("no route".into())))).start()
}

/// What the model was told last, besides the instruction.
fn told(world: &World) -> String {
    world.model.contexts.lock().unwrap().last().unwrap().memory_context.clone()
}

#[tokio::test(start_paused = true)]
async fn the_model_hears_what_was_asked_and_what_was_done() {
    let world = world(form()).start();
    let first = cut_off(&world).await;
    assert_eq!((first.end, first.can_continue), (TurnEnd::Cancelled, true));
    assert_eq!(world.engine.unfinished().as_deref(), Some("Fill in the form"));

    let second = world.engine.submit(CONTINUE).await;
    let told = told(&world);
    for part in ["cut off (Manual control)", "It was: Fill in the form", "(Tick the terms): ok", "(Choose a country): ok"] {
        assert!(told.contains(part), "{part} is missing from:\n{told}");
    }
    assert_eq!((second.end, second.can_continue, second.task_id), (TurnEnd::Succeeded, false, first.task_id));
    assert_eq!((world.engine.unfinished(), world.task_state(&second)), (None, TaskState::Completed));
}

#[tokio::test(start_paused = true)]
async fn an_action_in_the_middle_of_which_it_was_stopped_is_uncertain() {
    let model = Model::script(vec![done(vec![named(open_app("Notes"), "Open Notes")]), done(vec![])]);
    let world = world(model).launch(ms(5_000)).start();
    let turn = world.submit("Write a note");
    until(|| world.desktop.count(Kind::OpenApp) == 1).await;
    world.engine.interrupt("Stop").await;
    turn.await.unwrap();
    world.engine.submit(CONTINUE).await;
    assert!(told(&world).contains("(Open Notes): was cut off, so it may or may not have happened"), "{}", told(&world));
}

#[tokio::test(start_paused = true)]
async fn a_text_that_a_field_refused_and_that_was_typed_then_is_not_uncertain() {
    for is_taken in [true, false] {
        let model = Model::answering(|context| {
            let replace = || vec![press("a", &[Modifier::MAIN_NAME]), named(type_text("Lisbon"), "Fill in the city")];
            Ok(match (context.user_instruction.as_str(), context.step_index) {
                ("Fill in the form", 0) => check(replace()),
                ("Fill in the form", _) => check(vec![wait(5_000)]),
                _ => done(vec![]),
            })
        });
        let field = field("Search", 100.0, 100.0).map(|field| Field { text: Some("Porto".into()), can_be_set: true, ..field });
        let world = world(model).showing(crate::support::form(field)).config(|config| config.sets_text = true).start();
        world.desktop.takes_texts.store(is_taken, Ordering::Relaxed);
        cut_off(&world).await;
        assert_eq!(world.desktop.typed(), if is_taken { "" } else { "Lisbon" });
        world.engine.submit(CONTINUE).await;
        let told = told(&world);
        assert!(told.contains("(Fill in the city): ") && !told.contains("may or may not have happened"), "{is_taken}: {told}");
    }
}

#[tokio::test(start_paused = true)]
async fn what_was_done_adds_up_over_several_interruptions() {
    let model = Model::answering(|context| {
        let reason = if context.user_instruction == CONTINUE { "Second" } else { "First" };
        Ok(if context.step_index == 0 { check(vec![named(click(10.0, 10.0), reason)]) } else { check(vec![wait(5_000)]) })
    });
    let world = world(model).start();
    for (count, instruction) in ["Do both", CONTINUE, CONTINUE].into_iter().enumerate() {
        let turn = world.submit(instruction);
        until(|| world.desktop.count(Kind::Wait) == count + 1).await;
        world.engine.interrupt("Stop").await;
        turn.await.unwrap();
        assert_eq!(world.engine.unfinished().as_deref(), Some("Do both"));
    }
    let told = told(&world);
    assert!(told.contains("(First): ok") && told.contains("(Second): ok"), "{told}");
}

#[tokio::test(start_paused = true)]
async fn steps_that_are_not_listed_are_mentioned() {
    let model = Model::answering(|context| {
        Ok(match (context.user_instruction.as_str(), context.step_index) {
            (CONTINUE, _) => done(vec![]),
            (_, step @ 0..25) => {
                let place = 10.0 + 20.0 * step as f64;
                check(vec![named(click(place, place), &format!("Row {step}"))])
            }
            _ => check(vec![wait(5_000)]),
        })
    });
    let world = world(model).max_steps(40).start();
    let turn = world.submit("Tick all rows");
    until(|| world.desktop.count(Kind::Wait) == 1).await;
    world.engine.interrupt("Stop").await;
    turn.await.unwrap();
    world.engine.submit(CONTINUE).await;
    let told = told(&world);
    assert!(told.contains("- 5 earlier steps") && !told.contains("(Row 4)") && told.contains("(Row 5)"), "{told}");
}

#[tokio::test(start_paused = true)]
async fn a_step_with_a_secret_in_it_is_still_known_to_be_done() {
    let secret = "Submit sk-abcdefghijklmnopqrstuvwx";
    let world = world(Model::script(vec![done(vec![named(click(10.0, 10.0), secret)]), done(vec![])]))
        .outcome(|action| Ok(ActionOutcome::failure(action, "No answer")))
        .start();
    world.engine.submit("Send the form").await;
    world.engine.submit(CONTINUE).await;
    let told = told(&world);
    assert!(told.contains("click (not shown): failed, but it may have happened") && !told.contains("sk-"), "{told}");
}

/// The model does not know whether something was sent. Until the user has answered, the work is not over.
#[tokio::test(start_paused = true)]
async fn a_question_from_the_model_keeps_what_was_done() {
    let model = Model::script(vec![
        check(vec![named(click(10.0, 10.0), "Send to Sam")]),
        say("Was the message to Robin sent?", ModelDecision::default()),
        done(vec![]),
    ]);
    let world = world(model).start();
    let asked = world.engine.submit("Send it to Sam and Robin").await;
    assert_eq!((asked.reply.as_str(), asked.can_continue), ("Was the message to Robin sent?", true));
    world.engine.submit(CONTINUE).await;
    let told = told(&world);
    assert!(told.contains("(Send to Sam): ok") && told.contains("with no actions and done: false"), "{told}");
}

#[tokio::test(start_paused = true)]
async fn why_it_ended_is_told_without_secrets_and_in_short() {
    for (error, expected) in
        [("Bad key sk-abcdefghijklmnopqrstuvwx".to_owned(), "cut off (not shown)"), ("no route ".repeat(100), "cut off (")]
    {
        let world = world(Model::answering(move |_| Err(ProviderError::Other(error.clone())))).start();
        world.engine.submit("Open the draft").await;
        let task = world.engine.current_task().unwrap();
        let reason = world.memory.unfinished(task.id).unwrap().unwrap().reason.unwrap();
        assert!(!reason.contains("sk-") && reason.chars().count() <= 120, "{reason}");
        world.engine.submit(CONTINUE).await;
        assert!(told(&world).contains(expected), "{}", told(&world));
    }
}

#[tokio::test(start_paused = true)]
async fn what_the_user_changes_on_the_way_is_kept() {
    let model = Model::answering(|_| Err(ProviderError::Other("no route".into())));
    let world = world(model).start();
    for instruction in ["Draw a house", "Go on, but use blue", "Please continue where you left off", CONTINUE] {
        world.engine.submit(instruction).await;
    }
    assert!(told(&world).contains("It was: Draw a house. Later: Go on, but use blue\n"), "{}", told(&world));
}

#[tokio::test(start_paused = true)]
async fn a_request_to_go_on_with_something_new_can_be_continued_itself() {
    let world = unreachable_model();
    let bare = world.engine.submit(CONTINUE).await;
    assert_eq!((bare.can_continue, world.engine.unfinished()), (false, None));
    let next = world.engine.submit("Continue with the next email").await;
    assert!(next.can_continue);
    assert_eq!(world.engine.unfinished().as_deref(), Some("Continue with the next email"));
}

#[tokio::test(start_paused = true)]
async fn another_instruction_in_between_does_not_lose_it() {
    let world = world(form()).start();
    cut_off(&world).await;
    let between = world.engine.submit("What time is it?").await;
    assert!(!told(&world).contains("[Unfinished Work]"), "it was not asked for");
    assert_eq!((between.end, world.task_state(&between)), (TurnEnd::Succeeded, TaskState::Interrupted));
    world.engine.submit("Please continue where you left off").await;
    assert!(told(&world).contains("It was: Fill in the form"));
}

#[tokio::test(start_paused = true)]
async fn it_goes_on_after_a_crash() {
    let world = world(form()).start();
    // What a turn has written down when Skyplane ends without a word.
    let task = world.memory.create_task("Form", TaskState::Active, "").unwrap();
    let mut work = world.memory.begin_work(task.id, "Fill in the form").unwrap();
    work.steps.push("click (Tick the terms): ok".into());
    world.memory.save_work(&work).unwrap();

    world.engine.resume_last_task();
    assert_eq!(world.engine.unfinished().as_deref(), Some("Fill in the form"));
    assert_eq!(world.engine.submit(CONTINUE).await.task_id, task.id);
    let told = told(&world);
    assert!(told.contains("cut off (Skyplane was closed)") && told.contains("(Tick the terms): ok"), "{told}");
}

#[tokio::test(start_paused = true)]
async fn steps_are_written_down_before_the_turn_ends() {
    let world = world(form()).start();
    let turn = world.submit("Fill in the form");
    until(|| world.desktop.count(Kind::Wait) == 1).await;
    let task = world.engine.current_task().unwrap();
    let work = world.memory.unfinished(task.id).unwrap().unwrap();
    assert_eq!((work.steps.len(), work.reason), (2, None));
    world.engine.interrupt("Stop").await;
    turn.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_failure_can_be_continued_and_a_refusal_cannot() {
    let failing = unreachable_model();
    let result = failing.engine.submit("Open the draft").await;
    assert_eq!((result.end, result.can_continue), (TurnEnd::Failed, true));
    assert_eq!(failing.engine.unfinished().as_deref(), Some("Open the draft"));

    let asking = world(Model::script(vec![done(vec![press("q", &[Modifier::MAIN_NAME])])])).start();
    let turn = asking.submit("Quit");
    let pending = asking.confirmation().await;
    asking.engine.respond_to_confirmation(&pending.id, false);
    let result = turn.await.unwrap();
    assert_eq!((result.end, result.can_continue, asking.engine.unfinished()), (TurnEnd::Failed, false, None));
}

#[tokio::test(start_paused = true)]
async fn a_click_that_failed_may_have_arrived() {
    let model = Model::script(vec![done(vec![named(click(10.0, 10.0), "Send the message")]), done(vec![])]);
    let world = world(model).outcome(|action| Ok(ActionOutcome::failure(action, "No answer"))).start();
    assert_eq!(world.engine.submit("Send it to Sam").await.end, TurnEnd::Failed);
    world.engine.submit(CONTINUE).await;
    assert!(told(&world).contains("(Send the message): failed, but it may have happened. No answer"), "{}", told(&world));
}

#[tokio::test(start_paused = true)]
async fn doing_it_again_from_the_start_leaves_nothing_to_go_on_with() {
    let calls = std::sync::atomic::AtomicUsize::new(0);
    let world = world(Model::answering(move |_| match calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) {
        0 => Err(ProviderError::Other("no route".into())),
        _ => Ok(done(vec![])),
    }))
    .start();
    world.engine.submit("Open the draft").await;
    assert!(world.engine.unfinished().is_some());
    world.engine.submit("Open the draft").await;
    assert_eq!(world.engine.unfinished(), None);
}

#[tokio::test(start_paused = true)]
async fn a_secret_is_not_written_down() {
    let world = world(form()).start();
    let turn = world.engine.submit("Log in with sk-abcdefghijklmnopqrstuvwx").await;
    assert_eq!(turn.end, TurnEnd::Succeeded);
    let failing = unreachable_model();
    failing.engine.submit("Log in with sk-abcdefghijklmnopqrstuvwx").await;
    assert_eq!(failing.engine.unfinished(), None);
}
