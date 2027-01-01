//! Saved routines, run by their name or by the model.

use crate::support::*;
use cg_core::engine::TurnEnd;
use cg_core::models::{ActionOutcome, DesktopAction, DesktopActionKind as Kind, ModelDecision, ScreenFrame, TurnContext};
use cg_core::ports::{DesktopError, Installed};
use cg_core::routines::{Routine, Step};

fn save(world: &World, name: &str, steps: &[&str]) {
    let step = |text: &&str| Step { instruction: (*text).into(), actions: vec![format!("Click {text}")], ..Step::default() };
    Routine { name: name.into(), steps: steps.iter().map(step).collect() }.save(&world.memory).unwrap();
}

fn run_routine(name: &str) -> DesktopAction {
    DesktopAction { text: Some(name.into()), ..DesktopAction::new(Kind::RunRoutine) }
}

fn is_step(context: &TurnContext) -> bool {
    context.memory_context.contains("[Running Routine]")
}

fn asked(world: &World) -> Vec<String> {
    world.model.contexts.lock().unwrap().iter().map(|context| context.user_instruction.clone()).collect()
}

/// Runs "Daily report" first and then clicks. Each step of a routine is a click.
fn agent() -> Model {
    Model::answering(|context| {
        Ok(match context.user_instruction.as_str() {
            "Broken" => say("The budget is not open.", ModelDecision::default()),
            _ if is_step(context) => done(vec![click(1.0, 1.0)]),
            _ if context.previous_outcomes.is_empty() => check(vec![run_routine("daily report")]),
            _ => done(vec![click(2.0, 2.0)]),
        })
    })
}

#[tokio::test(start_paused = true)]
async fn the_model_can_run_a_routine_and_go_on() {
    let world = world(agent()).start();
    save(&world, "Daily report", &["One", "Two"]);
    let instruction = "Do my report for today and then tell Anna";
    let result = world.engine.submit(instruction).await;
    assert_eq!(result.end, TurnEnd::Succeeded, "{}", result.reply);
    assert_eq!(asked(&world), [instruction, "One", "Two", instruction]);
    assert_eq!(world.desktop.kinds(), [Kind::Click; 3], "the desktop never hears of the routine itself");
    let contexts = world.model.contexts.lock().unwrap();
    assert!(contexts[0].memory_context.contains("[Saved Routines]\n- Daily report: One → Two"));
    assert!(contexts[1].memory_context.contains("step 1 of 2 of the routine \"Daily report\""));
    assert!(contexts[1].memory_context.contains("these actions did it: Click One."));
    assert!(contexts[1].previous_outcomes.is_empty() && contexts[2].previous_outcomes.is_empty());
    let last = &contexts[3].previous_outcomes;
    assert_eq!((last.len(), last[0].kind, last[0].succeeded), (1, Kind::RunRoutine, true));
    assert!(contexts.windows(2).all(|pair| pair[0].frame.sequence < pair[1].frame.sequence), "each has a look of its own");
    assert_eq!(contexts[0].task_id, contexts[3].task_id);
    assert_ne!(contexts[0].task_id, contexts[1].task_id, "the steps are not mixed with the conversation");
}

#[tokio::test(start_paused = true)]
async fn a_routine_is_not_begun_while_the_answer_is_still_being_written() {
    let world = world(agent().streaming().delay(ms(50))).start();
    save(&world, "Daily report", &["One"]);
    assert_eq!(world.engine.submit("Do my report").await.end, TurnEnd::Succeeded);
    assert_eq!(asked(&world), ["Do my report", "One", "Do my report"]);
}

#[tokio::test(start_paused = true)]
async fn a_step_that_fails_ends_the_whole_turn() {
    let world = world(agent()).start();
    save(&world, "Daily report", &["One", "Broken", "Three"]);
    let result = world.engine.submit("Do my report").await;
    assert_eq!(result.end, TurnEnd::Failed);
    assert_eq!(result.reply, "“Daily report” stopped at step 2 of 3. The budget is not open.");
    assert_eq!(asked(&world), ["Do my report", "One", "Broken"], "nothing is done twice");
}

#[tokio::test(start_paused = true)]
async fn sending_is_asked_about_only_if_the_user_did_not_ask_for_the_routine() {
    for (said, asks) in [
        ("Daily report", false),
        ("Get everything ready for the evening", true),
        // This allows another message.
        ("Do my report and send Anna a thank you", true),
    ] {
        let model = Model::answering(|context| {
            Ok(match context.previous_outcomes.is_empty() {
                true if is_step(context) => {
                    let send = DesktopAction { reason: "Send the message".into(), ..press("return", &[]) };
                    done(vec![send])
                }
                true => check(vec![run_routine("Daily report")]),
                false => done(vec![]),
            })
        });
        let world = world(model).showing(in_app("Slack", "com.slack.Slack")).start();
        save(&world, "Daily report", &["Send this message in the active chat"]);
        let turn = world.submit(said);
        if asks {
            let asked = world.confirmation().await;
            assert!(world.desktop.kinds().is_empty());
            world.engine.respond_to_confirmation(&asked.id, true);
        }
        assert_eq!(turn.await.unwrap().end, TurnEnd::Succeeded, "{said}");
        assert_eq!(world.desktop.kinds(), [Kind::PressKey]);
    }
}

#[tokio::test(start_paused = true)]
async fn a_routine_can_hold_another_one_but_not_itself() {
    let model = Model::answering(|context| {
        Ok(match (context.user_instruction.as_str(), context.previous_outcomes.last()) {
            ("Do the report", None) => check(vec![run_routine("Daily report")]),
            ("Do the evening", None) => check(vec![run_routine("Evening")]),
            ("Do the evening", Some(outcome)) if !outcome.succeeded => say(&outcome.detail, ModelDecision::default()),
            (_, None) => done(vec![click(1.0, 1.0)]),
            _ => done(vec![]),
        })
    });
    let world = world(model).start();
    save(&world, "Daily report", &["One"]);
    save(&world, "Evening", &["Do the report", "Do the evening"]);
    let result = world.engine.submit("Evening").await;
    assert_eq!(result.reply, "“Evening” stopped at step 2 of 2. There is no such routine, or it is running already");
    assert_eq!(world.desktop.kinds(), [Kind::Click]);
    let contexts = world.model.contexts.lock().unwrap();
    assert!(contexts[0].memory_context.contains("[Saved Routines]\n- Daily report: One"));
    assert!(contexts.iter().all(|context| !context.memory_context.contains("- Evening:")), "it is running");
}

#[tokio::test(start_paused = true)]
async fn an_unknown_routine_leaves_the_model_to_find_another_way() {
    let world = world(agent()).start();
    let result = world.engine.submit("Do my report").await;
    assert_eq!((result.end, world.desktop.kinds()), (TurnEnd::Succeeded, vec![Kind::Click]));
    assert!(!result.outcomes[0].succeeded);
    assert!(!world.model.contexts.lock().unwrap()[0].memory_context.contains("Routine"));
}

#[tokio::test(start_paused = true)]
async fn interrupting_ends_the_routine_and_the_turn() {
    let model = Model::answering(|context| {
        Ok(if is_step(context) { check(vec![wait(5_000)]) } else { check(vec![run_routine("Daily report")]) })
    });
    let world = world(model).start();
    save(&world, "Daily report", &["One", "Two"]);
    let turn = world.submit("Do my report");
    until(|| world.desktop.count(Kind::Wait) == 1).await;
    world.engine.notify_user_input(false).await;
    assert_eq!(turn.await.unwrap().end, TurnEnd::Cancelled);
    assert_eq!(asked(&world), ["Do my report", "One"]);
}

#[tokio::test(start_paused = true)]
async fn a_routine_waits_for_a_look_at_what_the_action_before_it_did() {
    let model = Model::answering(|context| {
        Ok(match context.previous_outcomes.last() {
            _ if is_step(context) => done(vec![click(1.0, 1.0)]),
            None => ModelDecision { done: true, ..check(vec![open_app("Slack"), run_routine("Daily report")]) },
            Some(outcome) if !outcome.succeeded => check(vec![run_routine("Daily report")]),
            Some(_) => done(vec![]),
        })
    });
    let world = world(model).start();
    save(&world, "Daily report", &["One", "Two"]);
    assert_eq!(world.engine.submit("Do it").await.end, TurnEnd::Succeeded);
    assert_eq!(asked(&world), ["Do it", "Do it", "One", "Two", "Do it"]);
    let contexts = world.model.contexts.lock().unwrap();
    assert!(contexts[1..].iter().all(|context| context.ms_since_last_action.is_some()), "it may still be loading");
}

#[tokio::test(start_paused = true)]
async fn going_on_after_a_routine_stopped_tells_what_is_done() {
    let world = world(agent()).start();
    save(&world, "Daily report", &["One", "Broken", "Three"]);
    world.engine.submit("Daily report").await;
    world.engine.submit("continue").await;
    let contexts = world.model.contexts.lock().unwrap();
    let after = contexts.iter().find(|context| context.user_instruction == "continue").unwrap();
    let told = "The routine “Daily report” stopped. Steps done: One. Not finished: Broken → Three.";
    assert!(after.recent_history.iter().any(|message| message.text == told), "{:?}", after.recent_history);
    let left = &after.memory_context;
    assert!(left.contains("It was: Daily report\n") && left.contains("Stopped after 1 of 3 steps"), "{left}");
}

#[tokio::test]
async fn a_fault_in_a_step_is_still_known_as_one() {
    let model = Model::answering(|context| match context.user_instruction.as_str() {
        "Two" => Err(cg_core::ports::ProviderError::Other("no route".into())),
        _ => Ok(done(vec![])),
    });
    let world = world(model).start();
    save(&world, "Daily report", &["One", "Two"]);
    let result = world.engine.submit("Daily report").await;
    assert_eq!(result.reply, "“Daily report” stopped at step 2 of 2. Model error: no route");
    assert_eq!(result.fault.map(|fault| fault.source), Some(cg_core::engine::Source::Model));
}

// Steps that only open something

fn apps(name: &str) -> Installed {
    match name {
        "Firefox" | "Notes" => Installed::One(name.into()),
        _ => Installed::None,
    }
}

/// Everything that is opened comes to the front at once, a page in Firefox.
fn comes_up(action: &DesktopAction, screen: &mut ScreenFrame) {
    let Some(name) = action.app_name.as_deref().filter(|_| action.kind.opens()) else { return };
    let is_page = name.contains("://");
    screen.frontmost_app = if is_page { "Firefox" } else { name }.into();
    screen.window_title = format!("{name} is open");
}

#[tokio::test(start_paused = true)]
async fn steps_that_only_open_something_need_no_model() {
    let world = world(agent()).installed(apps).on_action(comes_up).start();
    let steps = ["open Notes", "abre Firefox", "go to github.com", "ve a example.com", "cambia a Notes", "One"];
    save(&world, "Daily report", &steps);
    let result = world.engine.submit("Daily report").await;
    assert_eq!(result.end, TurnEnd::Succeeded, "{}", result.reply);
    assert_eq!(asked(&world), ["One"]);
    assert_eq!(world.desktop.opened(), ["Notes", "Firefox", "https://github.com", "https://example.com", "Notes"]);
    let contexts = world.model.contexts.lock().unwrap();
    assert_eq!(contexts[0].frame.frontmost_app, "Notes", "the next step sees what was opened");
    assert!(contexts[0].ms_since_last_action.is_some());
}

#[tokio::test(start_paused = true)]
async fn a_step_that_opens_what_is_in_front_already_needs_no_model() {
    let world = world(agent()).installed(apps).showing(in_app("Notes", "org.notes")).start();
    save(&world, "Daily report", &["switch to Notes"]);
    assert_eq!(world.engine.submit("Daily report").await.end, TurnEnd::Succeeded);
    assert_eq!((world.model.calls(), world.desktop.kinds()), (0, vec![Kind::FocusApp]));
}

#[tokio::test(start_paused = true)]
async fn a_step_that_does_more_than_open_something_goes_to_the_model() {
    let steps = [
        "open Firefox and search for cats",
        "abre Firefox y busca gatos",
        "open Notes and open Firefox",
        "go to YouTube and search for cats",
        "open Photoshop",
        "press escape",
    ];
    for step in steps {
        let world = world(agent()).installed(apps).on_action(comes_up).start();
        save(&world, "Daily report", &[step]);
        assert_eq!(world.engine.submit("Daily report").await.end, TurnEnd::Succeeded, "{step}");
        assert_eq!((asked(&world), world.desktop.kinds()), (vec![step.to_owned()], vec![Kind::Click]), "{step}");
    }
}

#[tokio::test(start_paused = true)]
async fn the_next_step_waits_until_what_was_opened_is_in_front() {
    for (step, app) in [("open Notes", "Notes"), ("go to github.com", "Firefox")] {
        let world = world(agent()).installed(apps).start();
        save(&world, "Daily report", &[step, "One"]);
        let turn = world.submit("Daily report");
        until(|| !world.desktop.kinds().is_empty()).await;
        // Something in the old window is not what was opened.
        world.screen.change(|screen| screen.window_title = "Draft (changed)".into());
        tokio::time::sleep(ms(1_000)).await;
        assert_eq!(world.model.calls(), 0, "{step}");
        world.screen.change(|screen| screen.frontmost_app = app.into());
        assert_eq!(turn.await.unwrap().end, TurnEnd::Succeeded, "{step}");
        assert_eq!(asked(&world), ["One"], "{step}");
        assert_eq!(world.model.contexts.lock().unwrap()[0].frame.frontmost_app, app, "{step}");
    }
}

#[tokio::test(start_paused = true)]
async fn the_model_takes_over_a_step_whose_opening_does_not_show() {
    // The browser was in front before, so only a change in it shows the page.
    for (step, front) in [("open Notes", "KWrite"), ("go to github.com", "KWrite"), ("go to github.com", "Firefox")] {
        let world = world(Model::script(vec![done(vec![])])).installed(apps).showing(in_app(front, "front")).start();
        save(&world, "Daily report", &[step]);
        assert_eq!(world.engine.submit("Daily report").await.end, TurnEnd::Succeeded, "{step}");
        assert_eq!((asked(&world), world.desktop.kinds()), (vec![step.to_owned()], vec![Kind::OpenApp]), "{step}");
        let contexts = world.model.contexts.lock().unwrap();
        let [told] = &contexts[0].previous_outcomes[..] else { panic!("{:?}", contexts[0].previous_outcomes) };
        assert!(told.succeeded && told.detail.contains("opened already"), "{told:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn the_model_takes_over_a_step_whose_opening_fails() {
    let world = world(agent())
        .installed(apps)
        .outcome(|action| match action.kind {
            Kind::OpenApp => Err(DesktopError::Failed("Notes did not come to the front".into())),
            _ => Ok(ActionOutcome::success(action, "ok")),
        })
        .start();
    save(&world, "Daily report", &["open Notes"]);
    assert_eq!(world.engine.submit("Daily report").await.end, TurnEnd::Succeeded);
    assert_eq!(asked(&world), ["open Notes"]);
    let contexts = world.model.contexts.lock().unwrap();
    assert_eq!(contexts[0].previous_outcomes[0].detail, "Notes did not come to the front");
}
