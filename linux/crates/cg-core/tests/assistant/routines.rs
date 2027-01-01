//! Teaching a routine once and having it done by its name.
//! How the engine does it is in `tests/engine/routines.rs`.

use crate::support::*;
use crate::world::*;
use cg_core::assistant::{Cue, Order, SharingState, Signal};
use cg_core::key_chord::Modifier;
use cg_core::models::{AssistantState, DesktopAction, DesktopActionKind as Kind, ModelDecision, TurnContext};
use cg_core::ports::SharingEvent;
use cg_core::routines::{Does, Routine, Step, Why};
use std::time::Duration;

fn labelled(reason: &str, action: DesktopAction) -> DesktopAction {
    DesktopAction { reason: reason.into(), ..action }
}

fn step(instruction: &str) -> Step {
    Step { instruction: instruction.into(), ..Step::default() }
}

fn is_replay(context: &TurnContext) -> bool {
    context.memory_context.contains("[Running Routine]")
}

fn save(user: &User, steps: &[&str]) {
    let routine = Routine { name: "Daily report".into(), steps: steps.iter().copied().map(step).collect() };
    routine.save(&user.world.memory).unwrap();
}

async fn notice(user: &User, part: &str) -> String {
    user.view_until(|view| view.notice.as_ref().is_some_and(|notice| notice.contains(part))).await.notice.unwrap()
}

/// Waits for a turn that ends with this answer.
async fn answered(user: &mut User, text: &str) {
    user.signal(|signal| *signal == Signal::Say(text.into())).await;
    user.view_until(|view| view.state == AssistantState::Idle).await;
    tokio::time::sleep(ms(50)).await;
}

fn asked(user: &User) -> Vec<String> {
    user.world.model.contexts.lock().unwrap().iter().map(|context| context.user_instruction.clone()).collect()
}

/// Clicks somewhere else each time, and only where the screen of that moment has it.
fn report_model() -> Model {
    Model::answering(|context| {
        let x = if is_replay(context) { 700.0 } else { 10.0 };
        Ok(match context.user_instruction.as_str() {
            "Broken" => ModelDecision { spoken_reply: "The budget is not open.".into(), ..ModelDecision::default() },
            other => done(vec![labelled(&format!("Click {other}"), click(x, 20.0))]),
        })
    })
}

#[tokio::test(start_paused = true)]
async fn a_task_taught_once_is_done_again_by_its_name() {
    let mut user = user(world(report_model()));
    user.starts_listening().await;
    user.view_until(|view| view.sharing == SharingState::On).await;
    user.says("Hey Skyplane, teach a routine");
    notice(&user, "Teach me one step at a time").await;
    user.says("Export the budget");
    notice(&user, "Learned step 1").await;
    user.says("Broken");
    user.view_until(|view| asked(&user).len() == 2 && matches!(view.state, AssistantState::Listening { .. })).await;
    user.says("Send the export");
    notice(&user, "Learned step 2").await;
    user.says("Save the routine as Daily report.");
    assert_eq!(notice(&user, "Saved").await, "Saved “Daily report” with 2 steps. Say its name to run it.");
    let saved = Routine::all(&user.world.memory).unwrap();
    let learned: Vec<_> = saved[0].steps.iter().map(|step| (step.instruction.as_str(), step.actions.join(", "))).collect();
    let click = |text| (text, format!("Click {text}"));
    assert_eq!(learned, [click("Export the budget"), click("Send the export")], "what failed is no step");

    let (calls, clicks) = (asked(&user).len(), user.world.desktop.count(Kind::Click));
    user.signals();
    user.says("Daily report!");
    until(|| user.world.desktop.count(Kind::Click) == clicks + 2).await;
    user.view_until(|view| matches!(view.state, AssistantState::Listening { .. })).await;
    assert_eq!(asked(&user)[calls..], ["Export the budget", "Send the export"]);
    let executed = user.world.desktop.executed.lock().unwrap();
    assert!(executed[clicks..].iter().all(|(action, _)| action.x == Some(700.0)), "not where it was when it was taught");
    let contexts = user.world.model.contexts.lock().unwrap();
    let (first, second) = (&contexts[calls], &contexts[calls + 1]);
    assert!(first.memory_context.contains("step 1 of 2 of the routine \"Daily report\""));
    assert!(first.memory_context.contains("these actions did it: Click Export the budget."));
    assert!(second.memory_context.contains("step 2 of 2"));
    assert!(second.frame.sequence > first.frame.sequence, "each step gets a look of its own");
    assert_eq!(first.task_id, second.task_id);
    assert!(contexts[..calls].iter().all(|before| before.task_id != first.task_id));
    assert_eq!(first.recent_history.len(), 1, "nothing from before is mixed in");
}

#[tokio::test(start_paused = true)]
async fn a_replay_ends_once_and_only_after_its_last_step() {
    let mut user = user(world(report_model()));
    save(&user, &["One", "Two", "Three"]);
    user.order(Order::Submit("run the daily report routine".into()));
    user.signal(|signal| *signal == Signal::Cue(Cue::Done)).await;
    assert_eq!(asked(&user), ["One", "Two", "Three"]);
    user.view_until(|view| view.state == AssistantState::Idle).await;
    assert_eq!(user.signals().iter().filter(|signal| **signal == Signal::Cue(Cue::Done)).count(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_step_that_does_not_fit_the_screen_stops_the_rest() {
    let mut user = user(world(report_model()));
    save(&user, &["One", "Broken", "Three"]);
    user.order(Order::Submit("Daily report".into()));
    let told = notice(&user, "stopped").await;
    assert_eq!(told, "“Daily report” stopped at step 2 of 3. The budget is not open.");
    user.signal(|signal| *signal == Signal::Draft("Daily report".into())).await;
    assert_eq!((asked(&user), user.world.desktop.count(Kind::Click)), (vec!["One".into(), "Broken".into()], 1));
}

#[tokio::test(start_paused = true)]
async fn input_is_not_sent_to_a_screen_that_changed_since_the_step_was_decided() {
    let model = Model::answering(|context| {
        Ok(if context.frame.frontmost_app == "KWrite" {
            done(vec![click(10.0, 20.0)])
        } else {
            say("Another window is in front.", ModelDecision::default())
        })
    })
    .delay(ms(300));
    let user = user(world(model));
    save(&user, &["One", "Two"]);
    user.order(Order::Submit("Daily report".into()));
    until(|| user.world.model.calls() == 1).await;
    user.world.screen.change(|now| {
        now.frontmost_app = "Mail".into();
        now.frontmost_app_id = "org.kde.kmail2".into();
        now.perceptual_hash = u64::MAX;
    });
    notice(&user, "stopped at step 1 of 2. Another window is in front.").await;
    assert_eq!(user.world.desktop.kinds(), []);
}

#[tokio::test(start_paused = true)]
async fn the_model_judges_the_screen_for_steps_that_could_do_without_it() {
    let model = Model::answering(|_| Ok(say("This is not the document.", ModelDecision::default())));
    let user = user(world(model));
    // Said by itself it presses the keys at once, whatever is in front.
    save(&user, &["Save"]);
    user.order(Order::Submit("Daily report".into()));
    notice(&user, "stopped at step 1 of 1").await;
    assert_eq!((user.world.model.calls(), user.world.desktop.kinds().len()), (1, 0));
}

#[tokio::test(start_paused = true)]
async fn a_replay_asks_again_before_a_risky_step() {
    let model = Model::script(vec![done(vec![press("q", &[Modifier::MAIN_NAME])])]);
    let mut user = user(world(model));
    save(&user, &["Quit", "Quit again"]);
    for approved in [true, false] {
        user.order(Order::Submit("Daily report".into()));
        for _ in 0..if approved { 2 } else { 1 } {
            let view = user.view_until(|view| view.confirmation.is_some()).await;
            user.order(Order::Answer { id: view.confirmation.unwrap().request.id, approved });
            user.view_until(|view| view.confirmation.is_none()).await;
        }
        if approved {
            user.signal(|signal| *signal == Signal::Cue(Cue::Done)).await;
        } else {
            notice(&user, "stopped at step 1 of 2. Action denied.").await;
        }
    }
    assert_eq!(user.world.desktop.kinds(), [Kind::PressKey, Kind::PressKey]);
}

#[tokio::test(start_paused = true)]
async fn the_user_can_end_a_replay_at_any_time() {
    for ends in [Order::Stop, Order::Submit("Something else".into())] {
        let model = Model::answering(|context| {
            Ok(if context.user_instruction == "One" { check(vec![wait(5_000)]) } else { done(vec![click(1.0, 1.0)]) })
        });
        let user = user(world(model));
        save(&user, &["One", "Two"]);
        user.order(Order::Submit("Daily report".into()));
        until(|| user.world.desktop.count(Kind::Wait) == 1).await;
        user.order(ends);
        user.view_until(|view| view.state == AssistantState::Idle).await;
        tokio::time::sleep(ms(300)).await;
        assert!(!asked(&user).contains(&"Two".to_owned()));
    }
}

#[tokio::test(start_paused = true)]
async fn taking_the_mouse_ends_the_whole_replay() {
    let user = user(world(report_model().delay(ms(150))));
    save(&user, &["One", "Two", "Three"]);
    user.order(Order::Submit("Daily report".into()));
    user.view_until(|view| view.state.label() == "Daily report: step 2 of 3").await;
    user.desktop.happens(SharingEvent::UserTookOver);
    user.view_until(|view| view.state == AssistantState::Idle).await;
    tokio::time::sleep(ms(400)).await;
    assert_eq!(user.world.desktop.count(Kind::Click), 1);
}

#[tokio::test(start_paused = true)]
async fn a_lesson_outlasts_the_microphone_and_can_be_given_up() {
    let user = user(world(report_model()));
    user.order(Order::Submit("Save the routine as Daily report".into()));
    notice(&user, "Nothing to save yet").await;
    user.order(Order::Submit("Teach a routine called Daily report".into()));
    notice(&user, "Teach me one step").await;
    user.order(Order::Submit("Save the routine".into()));
    notice(&user, "No step has worked yet").await;
    user.order(Order::Submit("One".into()));
    notice(&user, "Learned step 1").await;
    user.order(Order::Stop);
    user.view_until(|view| view.sharing == SharingState::Off).await;
    user.order(Order::Submit("Save the routine as copy".into()));
    notice(&user, "cannot be called “copy”").await;
    user.order(Order::Submit("Save the routine as stop watching".into()));
    notice(&user, "cannot be called “stop watching”").await;
    user.order(Order::Submit("Save the routine".into()));
    notice(&user, "Saved “Daily report” with 1 step.").await;

    user.order(Order::Submit("Teach a routine".into()));
    notice(&user, "Teach me one step").await;
    user.order(Order::Submit("Cancel the routine".into()));
    notice(&user, "Canceled the routine.").await;
    assert_eq!(asked(&user), ["One"], "none of this is for the model");
}

#[tokio::test(start_paused = true)]
async fn a_replay_waits_for_consent_to_see_the_screen() {
    let mut user = careful_user(world(report_model()));
    save(&user, &["One", "Two"]);
    user.order(Order::Submit("Daily report".into()));
    user.view_until(|view| view.request.as_deref() == Some("Daily report")).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(user.world.model.calls(), 0);
    user.order(Order::ShareScreen(None));
    user.signal(|signal| *signal == Signal::Cue(Cue::Done)).await;
    assert_eq!(asked(&user), ["One", "Two"]);
}

#[tokio::test(start_paused = true)]
async fn a_step_finished_by_a_second_instruction_is_learned_whole() {
    let model = Model::answering(|context| {
        let ask = |text: &str| say(text, ModelDecision::default());
        Ok(match context.user_instruction.as_str() {
            "Export the report" => ask("Which report?"),
            "Print it" => ask("Reached the step limit."),
            other => done(vec![labelled(&format!("Click {other}"), click(1.0, 1.0))]),
        })
    });
    let mut user = user(world(model));
    user.order(Order::Submit("Teach a routine".into()));
    notice(&user, "Teach me one step").await;
    user.order(Order::Submit("Export the report".into()));
    answered(&mut user, "Which report?").await;
    user.order(Order::Submit("The June one".into()));
    notice(&user, "Learned step 1").await;
    user.order(Order::Submit("Print it".into()));
    answered(&mut user, "Reached the step limit.").await;
    user.order(Order::Submit("Continue".into()));
    notice(&user, "Learned step 2").await;
    user.order(Order::Submit("Save the routine as June".into()));
    notice(&user, "Saved").await;
    let steps = &Routine::all(&user.world.memory).unwrap()[0].steps;
    let learned: Vec<_> = steps.iter().map(|step| step.instruction.as_str()).collect();
    assert_eq!(learned, ["Export the report (The June one)", "Print it"]);
    let contexts = user.world.model.contexts.lock().unwrap();
    assert!(contexts.iter().all(|context| context.task_id == contexts[0].task_id), "an answer needs its question");
}

#[tokio::test(start_paused = true)]
async fn a_routine_cannot_be_saved_as_one_of_its_own_steps() {
    let user = user(world(report_model()));
    save(&user, &["One"]);
    user.order(Order::Submit("Teach a routine".into()));
    notice(&user, "Teach me one step").await;
    user.order(Order::Submit("Daily report".into()));
    notice(&user, "Learned step 1").await;
    user.order(Order::Submit("Save the routine as daily report".into()));
    notice(&user, "one of its own steps").await;
    assert_eq!(Routine::all(&user.world.memory).unwrap()[0].steps, [step("One")], "the first one is still there");
}

#[tokio::test(start_paused = true)]
async fn saving_does_not_silently_drop_the_step_that_it_stops() {
    for goes_on in [true, false] {
        let model = Model::answering(|context| {
            let is_long = context.user_instruction == "Two";
            Ok(if is_long { check(vec![wait(5_000)]) } else { done(vec![click(1.0, 1.0)]) })
        });
        let user = user(world(model));
        user.starts_listening().await;
        user.view_until(|view| view.sharing == SharingState::On).await;
        user.says("Teach a routine");
        notice(&user, "Teach me one step").await;
        user.says("One");
        notice(&user, "Learned step 1").await;
        user.says("Two");
        until(|| user.world.desktop.count(Kind::Wait) == 1).await;
        user.says("Save the routine as Daily report");
        notice(&user, "“Two” was stopped").await;
        if goes_on {
            user.says("Continue");
            notice(&user, "Learned step 2").await;
        }
        user.says("Save the routine as Daily report");
        notice(&user, if goes_on { "with 2 steps" } else { "with 1 step." }).await;
        let steps = &Routine::all(&user.world.memory).unwrap()[0].steps;
        assert_eq!(steps.last().unwrap().instruction, if goes_on { "Two" } else { "One" });
    }
}

#[tokio::test(start_paused = true)]
async fn a_lesson_begins_without_the_conversation_before_it() {
    let user = user(world(report_model()));
    user.order(Order::Submit("Before".into()));
    until(|| user.world.desktop.count(Kind::Click) == 1).await;
    user.view_until(|view| view.state == AssistantState::Idle).await;
    user.order(Order::Submit("Teach a routine".into()));
    notice(&user, "Teach me one step").await;
    // Also what is asked while the user still speaks goes by the task that is current now.
    assert_ne!(user.world.engine.current_task().unwrap().id, user.world.model.contexts.lock().unwrap()[0].task_id);
}

#[tokio::test(start_paused = true)]
async fn a_step_that_was_stopped_is_learned_once_it_is_finished() {
    let model = Model::answering(|context| {
        Ok(if context.user_instruction == "continue" { done(vec![click(1.0, 1.0)]) } else { check(vec![wait(5_000)]) })
    });
    let user = user(world(model));
    user.order(Order::Submit("Teach a routine".into()));
    notice(&user, "Teach me one step").await;
    user.order(Order::Submit("Export the budget".into()));
    until(|| user.world.desktop.count(Kind::Wait) == 1).await;
    user.order(Order::Stop);
    user.view_until(|view| view.sharing == SharingState::Off).await;
    user.order(Order::Submit("continue".into()));
    notice(&user, "Learned step 1").await;
    user.order(Order::Submit("Save the routine as Budget".into()));
    notice(&user, "Saved").await;
    assert_eq!(Routine::all(&user.world.memory).unwrap()[0].steps[0].instruction, "Export the budget");
}

#[tokio::test]
async fn a_model_that_fails_within_a_routine_is_told_with_the_settings_to_check() {
    let model = Model::answering(|_| Err(cg_core::ports::ProviderError::Other("no route".into())));
    let user = user(world(model));
    save(&user, &["One", "Two"]);
    user.order(Order::Submit("Daily report".into()));
    let told = notice(&user, "Settings").await;
    assert_eq!(
        told,
        "“Daily report” stopped at step 1 of 2. Couldn't get an answer from Test: no route. Check Settings → Agent."
    );
}

/// What was recorded for the first step of the only routine.
fn recorded(user: &User) -> Vec<Does> {
    let routines = Routine::all(&user.world.memory).unwrap();
    routines[0].steps[0].recorded.iter().map(|action| action.does.clone()).collect()
}

#[tokio::test(start_paused = true)]
async fn both_parts_of_a_step_keep_their_actions() {
    for (first_reply, second) in [("Which report?", "The June one"), ("Reached the step limit.", "Continue")] {
        let model = Model::answering(move |context| {
            Ok(match (context.user_instruction.as_str(), context.previous_outcomes.is_empty()) {
                ("Export the budget", true) => check(vec![open_app("Notes")]),
                ("Export the budget", false) => say(first_reply, ModelDecision::default()),
                // Only the first part of the instruction has these words.
                (_, true) => check(vec![type_text("the budget")]),
                _ => done(vec![type_text("something else")]),
            })
        });
        let mut user = user(world(model));
        user.order(Order::Submit("Teach a routine called Report".into()));
        notice(&user, "Teach me one step").await;
        user.order(Order::Submit("Export the budget".into()));
        answered(&mut user, first_reply).await;
        user.order(Order::Submit(second.into()));
        notice(&user, "Learned step 1").await;
        user.order(Order::Submit("Save the routine".into()));
        notice(&user, "Saved").await;
        let not_said = Does::NotRepeatable(Why::NotSaid);
        assert_eq!(recorded(&user), [Does::Open("Notes".into()), Does::Text("the budget".into()), not_said], "{second}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_step_that_was_stopped_keeps_what_was_done_before() {
    // While it waits, and while the model still writes the rest of its answer.
    for is_writing in [false, true] {
        let model = Model::answering(move |context| {
            Ok(match (context.user_instruction.as_str(), context.previous_outcomes.is_empty()) {
                ("continue", _) => done(vec![press("s", &[Modifier::MAIN_NAME])]),
                (_, true) => check(vec![open_app("Notes")]),
                _ => check(vec![wait(5_000)]),
            })
        });
        let model = if is_writing { model.streaming().delay(ms(1_000)) } else { model };
        let user = user(world(model));
        user.order(Order::Submit("Teach a routine called Budget".into()));
        notice(&user, "Teach me one step").await;
        user.order(Order::Submit("Export the budget".into()));
        until(|| user.world.desktop.count(if is_writing { Kind::OpenApp } else { Kind::Wait }) == 1).await;
        user.order(Order::Stop);
        user.view_until(|view| view.sharing == SharingState::Off).await;
        user.order(Order::Submit("continue".into()));
        notice(&user, "Learned step 1").await;
        user.order(Order::Submit("Save the routine".into()));
        notice(&user, "Saved").await;
        let save = Does::Keys(format!("{}+s", Modifier::MAIN.name()));
        assert_eq!(recorded(&user), [Does::Open("Notes".into()), save], "{is_writing}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_step_that_was_stopped_twice_keeps_all_of_its_parts() {
    let model = Model::answering(|context| {
        Ok(match (context.user_instruction.as_str(), context.previous_outcomes.is_empty()) {
            ("Export the budget", true) => check(vec![open_app("Notes")]),
            ("continue", true) => check(vec![open_app("Firefox")]),
            ("go on", _) => done(vec![open_app("Mail")]),
            _ => check(vec![wait(5_000)]),
        })
    });
    let user = user(world(model));
    user.order(Order::Submit("Teach a routine called Budget".into()));
    notice(&user, "Teach me one step").await;
    for (index, part) in ["Export the budget", "continue"].into_iter().enumerate() {
        user.order(Order::Submit(part.into()));
        until(|| user.world.desktop.count(Kind::Wait) == index + 1).await;
    }
    user.order(Order::Submit("go on".into()));
    notice(&user, "Learned step 1").await;
    user.order(Order::Submit("Save the routine".into()));
    notice(&user, "Saved").await;
    assert_eq!(recorded(&user), ["Notes", "Firefox", "Mail"].map(|name| Does::Open(name.into())));
}

#[tokio::test(start_paused = true)]
async fn an_instruction_that_is_stopped_before_it_begins_is_not_carried_out() {
    for ends in [Order::Stop, Order::Submit("Cancel the routine".into())] {
        let user = user(world(report_model()));
        user.order(Order::Submit("Teach a routine".into()));
        notice(&user, "Teach me one step").await;
        user.order(Order::Submit("One".into()));
        notice(&user, "Learned step 1").await;
        user.order(Order::Submit("Two".into()));
        // The window that the user came from does not have the keyboard back yet.
        tokio::time::sleep(ms(50)).await;
        user.order(ends);
        tokio::time::sleep(ms(1_000)).await;
        assert_eq!((asked(&user), user.world.desktop.count(Kind::Click)), (vec!["One".to_owned()], 1));
    }
}
