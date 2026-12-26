use crate::support::*;
use cg_core::engine::{STEP_LIMIT_REPLY, TurnEnd};
use cg_core::key_chord::Modifier;
use cg_core::memory::{MemoryScope, TaskState};
use cg_core::models::{
    ActionOutcome, AnnotationKind, AssistantState, ConfirmationSubject, DesktopAction, DesktopActionKind as Kind, MemoryUpdate,
    ModelDecision, Point2D, ScreenAnnotation, TurnEvent,
};
use cg_core::ports::{DesktopError, ProviderError};

const UNVERIFIED: &str = "Could not verify the task in this turn.";
const ACTION_FAILED: &str = "Could not complete the action: Not clickable. Check window focus and permissions.";

#[tokio::test(start_paused = true)]
async fn an_answer_without_actions_completes_the_task() {
    let (world, result) = world(Model::script(vec![say("It is a text editor.", done(vec![]))])).run("What is this?").await;
    assert_eq!((result.end, result.reply.as_str(), result.steps), (TurnEnd::Succeeded, "It is a text editor.", 1));
    assert_eq!(world.task_state(&result), TaskState::Completed);
    let history = world.memory.recent_history(result.task_id, 10).unwrap();
    let lines: Vec<_> = history.iter().map(|line| (line.role.as_str(), line.text.as_str())).collect();
    assert_eq!(lines, [("user", "What is this?"), ("assistant", "It is a text editor.")]);
}

#[tokio::test(start_paused = true)]
async fn an_answer_that_is_not_done_never_counts_as_success() {
    for (decision, reply) in [
        (say("Cannot locate the Save button.", ModelDecision::default()), "Cannot locate the Save button."),
        (ModelDecision::default(), UNVERIFIED),
        (ModelDecision { actions: vec![finish()], ..Default::default() }, UNVERIFIED),
    ] {
        let (world, result) = world(Model::script(vec![decision])).run("Click Save").await;
        assert_eq!((result.end, result.reply.as_str(), result.steps), (TurnEnd::Failed, reply, 1));
        assert_eq!(world.task_state(&result), TaskState::Active);
        assert_eq!(world.engine.metrics().succeeded_turns, 0);
    }
}

#[tokio::test(start_paused = true)]
async fn an_inconclusive_look_after_an_action_fails_and_keeps_the_outcome() {
    let model = Model::script(vec![check(vec![click(180.0, 200.0)]), say("The dialog did not open.", ModelDecision::default())]);
    let (_, result) = world(model).run("Open the dialog").await;
    assert_eq!((result.end, result.reply.as_str(), result.steps), (TurnEnd::Failed, "The dialog did not open.", 2));
    assert!(matches!(result.outcomes.as_slice(), [click] if click.succeeded && click.kind == Kind::Click));
}

#[tokio::test(start_paused = true)]
async fn a_click_with_finish_succeeds_in_one_step() {
    let (world, result) = world(Model::script(vec![done(vec![click(200.0, 200.0), finish()])])).run("Click Save").await;
    assert_eq!((result.end, result.steps), (TurnEnd::Succeeded, 1));
    assert_eq!(world.desktop.kinds(), [Kind::Click]);
}

#[tokio::test(start_paused = true)]
async fn done_with_a_requested_check_is_not_success_yet() {
    let decision = ModelDecision { done: true, ..check(vec![click(200.0, 220.0), finish()]) };
    let world = world(Model::script(vec![decision])).max_steps(1).start();
    let result = world.deny_more_steps(world.submit("Export")).await;
    assert_eq!((result.end, result.reply.as_str(), result.steps), (TurnEnd::Failed, STEP_LIMIT_REPLY, 1));
    assert_eq!(world.desktop.kinds(), [Kind::Click]);
}

#[tokio::test(start_paused = true)]
async fn an_action_that_is_not_done_leads_to_another_step() {
    let not_done = |action| ModelDecision { actions: vec![action], ..Default::default() };
    let model = Model::script(vec![not_done(click(160.0, 160.0)), done(vec![type_text("done")])]);
    let (world, result) = world(model).run("Focus and type done").await;
    assert_eq!((result.end, result.steps), (TurnEnd::Succeeded, 2));
    assert_eq!(world.desktop.kinds(), [Kind::Click, Kind::TypeText]);
}

#[tokio::test(start_paused = true)]
async fn a_task_without_more_steps_can_be_continued_later() {
    let world = world(six_lines()).max_steps(3).start();
    let result = world.deny_more_steps(world.submit("Type six lines")).await;
    assert_eq!((result.end, result.reply.as_str(), result.steps), (TurnEnd::Failed, STEP_LIMIT_REPLY, 3));
    assert!(result.can_continue);
    assert_eq!(world.task_state(&result), TaskState::Active);
}

/// Types a line in each step, and needs six of them.
fn six_lines() -> Model {
    let line =
        |line| ModelDecision { status_label: format!("Typing line {line}"), ..check(vec![type_text(&format!("line {line}"))]) };
    Model::script((0..6).map(line).chain([done(vec![])]).collect())
}

#[tokio::test(start_paused = true)]
async fn more_steps_go_on_where_the_turn_stopped() {
    let world = world(six_lines()).max_steps(3).start();
    let turn = world.submit("Type six lines");
    for used in [3, 6] {
        let asks = || matches!(world.engine.state(), AssistantState::AwaitingConfirmation(_)) && world.model.calls() == used;
        until(asks).await;
        let pending = world.confirmation().await;
        let ConfirmationSubject::MoreSteps { count: 3, reason } = &pending.subject else { panic!("{pending:?}") };
        assert!(reason.contains(&format!("{used} steps")) && reason.contains(&format!("line {}", used - 1)), "{reason}");
        assert_eq!(world.desktop.count(Kind::TypeText), used, "nothing goes on before the answer");
        // The user may do something else before they answer.
        world.screen.change(|now| now.window_title = format!("After {used}"));
        world.engine.respond_to_confirmation(&pending.id, true);
    }
    let result = turn.await.unwrap();
    assert_eq!((result.end, result.steps), (TurnEnd::Succeeded, 7));
    let typed: Vec<_> = world.desktop.executed.lock().unwrap().iter().filter_map(|(action, _)| action.text.clone()).collect();
    assert_eq!(typed, ["line 0", "line 1", "line 2", "line 3", "line 4", "line 5"]);
    let contexts = world.model.contexts.lock().unwrap();
    let place = |at: usize| (contexts[at].step_index, contexts[at].max_steps, contexts[at].previous_outcomes.len());
    assert_eq!((place(2), place(3), place(6)), ((2, 3, 2), (3, 6, 3), (6, 9, 6)));
    assert_eq!(contexts[3].frame.window_title, "After 3", "the screen is looked at again");
}

/// "Next" is at the same place on every page.
#[tokio::test(start_paused = true)]
async fn what_was_done_before_may_be_done_again_with_more_steps() {
    let next = || check(vec![click(200.0, 200.0)]);
    let world = world(Model::script(vec![next(), next(), done(vec![])])).max_steps(1).start();
    let turn = world.submit("Go through the pages");
    for calls in [1, 2] {
        until(|| world.model.calls() == calls && matches!(world.engine.state(), AssistantState::AwaitingConfirmation(_))).await;
        let pending = world.confirmation().await;
        world.engine.respond_to_confirmation(&pending.id, true);
    }
    assert_eq!(turn.await.unwrap().end, TurnEnd::Succeeded);
    assert_eq!(world.desktop.count(Kind::Click), 2);
}

#[tokio::test(start_paused = true)]
async fn an_interruption_while_more_steps_are_asked_for_keeps_the_work() {
    let world = world(six_lines()).max_steps(3).start();
    let turn = world.submit("Type six lines");
    let pending = world.confirmation().await;
    world.engine.interrupt("Stop").await;
    world.engine.respond_to_confirmation(&pending.id, true);
    let result = turn.await.unwrap();
    assert_eq!((result.end, result.can_continue, world.model.calls()), (TurnEnd::Cancelled, true, 3));
}

/// Pairs of actions in which the second relies on what the first leaves on the screen.
fn dependent_pairs() -> Vec<(DesktopAction, DesktopAction)> {
    let drag = DesktopAction { to_x: Some(320.0), to_y: Some(120.0), kind: Kind::Drag, ..click(120.0, 120.0) };
    vec![
        (click(240.0, 180.0), type_text("quarterly report")),
        (open_app("Notes"), type_text("Buy groceries")),
        (press("l", &[Modifier::MAIN_NAME]), type_text("https://example.com")),
        (scroll(), click(500.0, 520.0)),
        (drag, click(400.0, 400.0)),
        (wait(10), click(300.0, 300.0)),
        (click(300.0, 300.0), script("click(1, 2)")),
        (script("click(1, 2)"), click(300.0, 300.0)),
    ]
}

#[tokio::test(start_paused = true)]
async fn input_that_depends_on_an_earlier_action_waits_for_a_new_look() {
    for (first, second) in dependent_pairs() {
        let pair = format!("{} then {}", first.kind.as_str(), second.kind.as_str());
        let model = Model::script(vec![done(vec![first.clone(), second.clone(), finish()]), done(vec![second.clone()])]);
        let (world, result) = world(model)
            .on_action(|action, screen| {
                if let Some(app) = &action.app_name {
                    screen.frontmost_app = app.clone();
                }
                screen.window_title = "Updated".into();
            })
            .run("Do both")
            .await;
        assert_eq!((result.end, result.steps), (TurnEnd::Succeeded, 2), "{pair}");
        assert_eq!(world.desktop.kinds(), [first.kind, second.kind], "{pair}");

        let contexts = world.model.contexts.lock().unwrap();
        let [before, deferred] = contexts[1].previous_outcomes.as_slice() else {
            panic!("{pair}: {:?}", contexts[1].previous_outcomes)
        };
        assert_eq!(contexts[1].frame.window_title, "Updated", "{pair}");
        assert!(before.succeeded && !deferred.succeeded && deferred.skipped_due_to_stale_frame, "{pair}");
        assert!(world.desktop.executed.lock().unwrap()[1].1.window_title == "Updated", "{pair}: ran on the old screen");
    }
}

#[tokio::test(start_paused = true)]
async fn a_new_window_is_judged_by_its_own_safety_rules() {
    let model = Model::script(vec![done(vec![click(200.0, 200.0), type_text("hello")]), done(vec![type_text("hello")])]);
    let (world, result) = world(model)
        .on_action(|_, screen| {
            screen.frontmost_app = "KWalletManager".into();
            screen.frontmost_app_id = "org.kde.kwalletmanager5".into();
        })
        .run("Click and type")
        .await;
    assert_eq!((result.end, result.reply.as_str()), (TurnEnd::Failed, "Controlling this app is not allowed."));
    assert_eq!(world.desktop.kinds(), [Kind::Click]);
}

#[tokio::test(start_paused = true)]
async fn a_completed_click_is_never_repeated() {
    let again = DesktopAction { reason: "Click Submit again".into(), ..click(300.2, 299.9) };
    let model = Model::script(vec![check(vec![click(300.0, 300.0)]), done(vec![again])]);
    let (world, result) = world(model).run("Submit the form").await;
    assert_eq!((result.end, result.reply.as_str(), result.steps), (TurnEnd::Failed, UNVERIFIED, 3));
    assert_eq!(world.desktop.kinds(), [Kind::Click]);
    assert_eq!(result.outcomes.iter().map(|o| o.succeeded).collect::<Vec<_>>(), [true, false, false]);
}

#[tokio::test(start_paused = true)]
async fn a_model_of_small_steps_may_repeat_them_and_take_more() {
    // More clicks than others may have steps.
    let clicks = (0..5).map(|_| check(vec![click(300.0, 300.0)]));
    let clear = (0..2).map(|_| check(vec![press("BackSpace", &[])]));
    let model = Model::script(clicks.chain(clear).chain([done(vec![])]).collect()).with_small_steps();
    let world = world(model).max_steps(2).start();
    let result = world.submit("Add five and take two away").await.unwrap();
    assert_eq!((result.end, result.steps), (TurnEnd::Succeeded, 8), "{:?}", result.outcomes);
    assert_eq!((world.desktop.count(Kind::Click), world.desktop.count(Kind::PressKey)), (5, 2));
}

#[tokio::test(start_paused = true)]
async fn a_model_of_small_steps_presses_a_button_once_with_the_keyboard() {
    let twice = [
        [press("enter", &[]), press("enter", &[])],
        [press("enter", &[]), press("return", &[])],
        [press("space", &[]), press(" ", &[])],
        [type_text("\n"), type_text("\n")],
        [type_text(" "), type_text(" ")],
    ];
    for again in twice {
        let steps = again.into_iter().map(|action| check(vec![action]));
        let world = world(Model::script(steps.chain([done(vec![])]).collect()).with_small_steps()).start();
        let result = world.submit("Place the order").await.unwrap();
        assert_eq!(result.outcomes.iter().map(|o| o.succeeded).collect::<Vec<_>>(), [true, false], "{:?}", result.outcomes);
    }
}

#[tokio::test(start_paused = true)]
async fn a_model_of_small_steps_presses_return_after_each_text() {
    // Spaces are no text that Return could be for.
    let steps =
        [type_text("milk"), press("enter", &[]), type_text("bread"), press("enter", &[]), type_text(" "), press("enter", &[])];
    let model = Model::script(steps.into_iter().map(|action| check(vec![action])).chain([done(vec![])]).collect());
    let world = world(model.with_small_steps()).start();
    let result = world.submit("Add milk and bread").await.unwrap();
    let went = result.outcomes.iter().map(|outcome| outcome.succeeded).collect::<Vec<_>>();
    assert_eq!(went, [true, true, true, true, true, false], "{:?}", result.outcomes);
}

#[tokio::test(start_paused = true)]
async fn a_model_of_small_steps_is_stopped_too() {
    let model = Model::script(vec![check(vec![click(300.0, 300.0)])]).with_small_steps();
    let world = world(model).max_steps(2).start();
    let result = world.deny_more_steps(world.submit("Click it")).await;
    assert_eq!((result.end, result.reply.as_str(), result.steps), (TurnEnd::Failed, STEP_LIMIT_REPLY, 8));
}

#[tokio::test(start_paused = true)]
async fn completed_typing_is_not_repeated_even_when_the_screen_changes() {
    let model = Model::script(vec![check(vec![type_text("Hello")]), done(vec![type_text("Hello")])]);
    let (world, result) = world(model).on_action(|_, screen| screen.perceptual_hash = !0).run("Type Hello").await;
    assert_eq!(result.end, TurnEnd::Failed);
    assert_eq!(world.desktop.kinds(), [Kind::TypeText]);
}

#[tokio::test(start_paused = true)]
async fn enter_is_pressed_once_for_each_text() {
    let enter = || press("Return", &[]);
    let model = Model::script(vec![
        check(vec![type_text("example.com")]),
        check(vec![enter()]),
        check(vec![type_text("example.org")]),
        check(vec![enter()]),
        check(vec![enter()]),
        done(vec![]),
    ]);
    let (world, result) = world(model).run("Open both").await;
    assert_eq!(world.desktop.kinds(), [Kind::TypeText, Kind::PressKey, Kind::TypeText, Kind::PressKey]);
    assert_eq!(result.outcomes.last().unwrap().detail, "Skipped already-completed action: pressKey");
}

#[tokio::test(start_paused = true)]
async fn a_text_allows_only_return_again_and_only_in_its_own_application() {
    // The text goes to another application.
    let back_and_forth = vec![
        check(vec![press("Return", &[])]),
        check(vec![open_app("Notes")]),
        check(vec![type_text("Agenda")]),
        check(vec![open_app("Form")]),
        check(vec![press("Return", &[])]),
        done(vec![]),
    ];
    let form = in_app("Form", "org.example.Form");
    let (world, _) = world(Model::script(back_and_forth)).showing(form).on_action(switch_app).run("Send it").await;
    assert_eq!(world.desktop.count(Kind::PressKey), 1);

    let delete = || check(vec![press("delete", &[])]);
    let model = Model::script(vec![delete(), check(vec![type_text("report")]), delete(), done(vec![])]);
    let (world, _) = crate::support::world(model).run("Delete it").await;
    assert_eq!(world.desktop.count(Kind::PressKey), 1);
}

#[tokio::test(start_paused = true)]
async fn a_script_may_run_again_when_the_screen_changes() {
    let play = || script("while true do click(1, 2) end");
    let model = Model::script(vec![check(vec![play()]), check(vec![play()]), done(vec![])]);
    let (world, result) = world(model).on_action(|_, screen| screen.perceptual_hash = !screen.perceptual_hash).run("Play").await;
    assert_eq!(result.end, TurnEnd::Succeeded);
    assert_eq!(world.desktop.kinds(), [Kind::RunScript, Kind::RunScript]);
}

fn switch_app(action: &DesktopAction, screen: &mut cg_core::models::ScreenFrame) {
    if let Some(app) = &action.app_name {
        screen.frontmost_app = app.clone();
        screen.frontmost_app_id = format!("org.example.{app}");
    }
}

#[tokio::test(start_paused = true)]
async fn an_app_is_not_opened_again_but_the_turn_recovers() {
    let both = || done(vec![open_app("Notes"), type_text("Agenda")]);
    let model = Model::script(vec![both(), both(), done(vec![type_text("Agenda")])]);
    let (world, result) = world(model).on_action(switch_app).run("Write the agenda in Notes").await;
    assert_eq!((result.end, result.steps), (TurnEnd::Succeeded, 3));
    assert_eq!(world.desktop.kinds(), [Kind::OpenApp, Kind::TypeText]);
}

#[tokio::test(start_paused = true)]
async fn switching_back_to_an_earlier_app_is_allowed() {
    let model =
        Model::script(vec![check(vec![open_app("Notes")]), check(vec![open_app("Firefox")]), done(vec![open_app("Notes")])]);
    let (world, result) = world(model).on_action(switch_app).run("Notes, Firefox, then Notes").await;
    assert_eq!(result.end, TurnEnd::Succeeded);
    assert_eq!(world.desktop.kinds().len(), 3);
}

#[tokio::test(start_paused = true)]
async fn scrolling_repeats_only_while_the_screen_changes() {
    let model = Model::script(vec![check(vec![scroll()])]);
    let (world, result) = world(model).on_action(|_, screen| screen.ax_summary = "Row 2".into()).run("Scroll down").await;
    assert_eq!((result.end, result.steps), (TurnEnd::Failed, 4));
    assert_eq!(world.desktop.count(Kind::Scroll), 2);
}

#[tokio::test(start_paused = true)]
async fn scrolling_stops_after_three_times_even_when_the_screen_changes() {
    let model = Model::script(vec![check(vec![scroll()])]);
    let (world, _) = world(model).on_action(|_, screen| screen.ax_summary.push('x')).run("Scroll down").await;
    assert_eq!(world.desktop.count(Kind::Scroll), 3);
}

#[tokio::test(start_paused = true)]
async fn failed_input_ends_the_turn_without_a_second_try() {
    for error in [false, true] {
        let model = Model::script(vec![check(vec![click(150.0, 150.0), click(250.0, 250.0)])]);
        let (world, result) = world(model)
            .outcome(move |action| match error {
                true => Err(DesktopError::Failed("Not clickable.".into())),
                false => Ok(ActionOutcome::failure(action, "Not clickable")),
            })
            .run("Click both")
            .await;
        assert_eq!((result.end, result.reply.as_str()), (TurnEnd::Failed, ACTION_FAILED));
        assert_eq!(world.desktop.kinds(), [Kind::Click]);
        assert_eq!(*world.desktop.released.lock().unwrap(), 1);
    }
}

#[tokio::test(start_paused = true)]
async fn the_model_may_replan_after_a_failure_that_changed_nothing() {
    let refused_drop = DesktopAction { to_x: Some(9.0), to_y: Some(9.0), kind: Kind::Drag, ..click(5.0, 5.0) };
    for first in [open_app("Notse"), DesktopAction { kind: Kind::Move, ..click(1.0, 1.0) }, refused_drop] {
        let model = Model::script(vec![done(vec![first.clone()]), done(vec![click(10.0, 10.0)])]);
        let (world, result) = world(model)
            .outcome(|action| {
                Ok(match action.kind {
                    Kind::Click => ActionOutcome::success(action, "ok"),
                    kind => ActionOutcome { safe_to_replan: kind == Kind::Drag, ..ActionOutcome::failure(action, "Not found") },
                })
            })
            .run("Try")
            .await;
        assert_eq!((result.end, result.steps), (TurnEnd::Succeeded, 2), "{:?}", first.kind);
        assert_eq!(world.model.contexts.lock().unwrap()[1].previous_outcomes[0].detail, "Not found");
    }
}

#[tokio::test(start_paused = true)]
async fn an_unverifiable_result_is_a_failure() {
    let setup = world(Model::script(vec![done(vec![type_text("hi")])]));
    let world = setup.start();
    let lost = || Err(cg_core::ports::CaptureError("Display disconnected".into()));
    world.screen.fresh.lock().unwrap().extend([Ok(frame(2)), lost()]);
    let result = world.engine.submit("Type hi", None).await;
    assert_eq!((result.end, result.reply.as_str()), (TurnEnd::Failed, "Could not verify the result."));
    assert_eq!(world.desktop.kinds(), [Kind::TypeText]);
}

#[tokio::test(start_paused = true)]
async fn model_errors_are_shown_and_do_not_stick() {
    for (error, shown) in [
        (ProviderError::UserFacing("Sign in to Codex first.".into()), "Sign in to Codex first."),
        (ProviderError::Other("status 500".into()), "Model error: status 500"),
    ] {
        let setup = world(Model::answering(move |_| Err(error.clone())));
        let (world, result) = setup.run("Hello").await;
        assert_eq!((result.end, result.reply.as_str()), (TurnEnd::Failed, shown));
        assert_eq!(world.engine.state().label(), format!("Error: {shown}"));
        assert_eq!(world.engine.submit("Again", None).await.end, TurnEnd::Failed, "a new turn starts normally");
    }
}

#[tokio::test(start_paused = true)]
async fn the_model_can_rename_the_task_and_leave_notes() {
    let note = |scope: &str, key: &str| MemoryUpdate { scope: scope.into(), key: key.into(), value: "v".into() };
    let decision = ModelDecision {
        task_title: Some("Edit the draft".into()),
        memory_updates: vec![note("preference", "theme"), note("global", "editor"), note("task", "progress")],
        ..done(vec![])
    };
    let (world, result) = world(Model::script(vec![decision])).run("Edit").await;
    assert_eq!(world.memory.task(result.task_id).unwrap().unwrap().title, "Edit the draft");
    assert_eq!(world.engine.current_task().unwrap().title, "Edit the draft");
    for (scope, key) in
        [(MemoryScope::Preference, "theme"), (MemoryScope::Global, "editor"), (MemoryScope::Task(result.task_id), "progress")]
    {
        assert_eq!(world.memory.notes(Some(scope)).unwrap()[0].key, key);
    }
}

#[tokio::test(start_paused = true)]
async fn continue_goes_on_with_the_last_unfinished_task() {
    let setup = world(Model::script(vec![done(vec![])]));
    let world = setup.start();
    let old = world.memory.create_task("Report", TaskState::Interrupted, "").unwrap();
    assert_eq!(world.engine.submit("Continúa, please continue", None).await.task_id, old.id);
    let new = world.engine.start_new_task("Another").unwrap();
    assert_eq!(world.engine.submit("Something else", None).await.task_id, new.id);
}

// Drawing

fn ring(label: &str) -> ScreenAnnotation {
    ScreenAnnotation {
        point: Some(Point2D::new(200.0, 200.0)),
        label: Some(label.into()),
        ..ScreenAnnotation::new(AnnotationKind::TargetRing)
    }
}

fn annotate(annotation: ScreenAnnotation) -> DesktopAction {
    DesktopAction { annotation: Some(annotation), ..DesktopAction::new(Kind::Annotate) }
}

fn drawn(events: &mut tokio::sync::mpsc::UnboundedReceiver<TurnEvent>) -> Vec<Vec<String>> {
    std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|event| match event {
            TurnEvent::AnnotationsUpdated { annotations, .. } => Some(annotations.into_iter().filter_map(|a| a.label).collect()),
            _ => None,
        })
        .collect()
}

#[tokio::test(start_paused = true)]
async fn drawings_complete_a_turn_and_add_up() {
    let decision = done(vec![annotate(ring("a")), annotate(ring("b")), click(200.0, 200.0)]);
    let world = world(Model::script(vec![decision])).start();
    let mut events = world.engine.subscribe();
    let result = world.engine.submit("Show me and click", None).await;
    assert_eq!((result.end, result.steps, result.outcomes.len()), (TurnEnd::Succeeded, 1, 3));
    assert_eq!(world.desktop.kinds(), [Kind::Click]);
    assert_eq!(drawn(&mut events), [vec!["a"], vec!["a", "b"]]);
}

#[tokio::test(start_paused = true)]
async fn a_streamed_drawing_is_not_shown_twice() {
    let decision = ModelDecision { annotations: vec![ring("a"), ring("b")], ..Default::default() };
    let world = world(Model::script(vec![decision]).streaming()).start();
    let mut events = world.engine.subscribe();
    let result = world.engine.submit("Point at it", None).await;
    assert_eq!(result.end, TurnEnd::Succeeded, "a drawing answers the question, done or not");
    assert_eq!(drawn(&mut events), [vec!["a"], vec!["a", "b"]]);
}

fn stroke(y: f64) -> DesktopAction {
    let points = vec![Point2D::new(100.0, y), Point2D::new(200.0, y + 9.0), Point2D::new(300.0, y)];
    DesktopAction { points: Some(points), ..DesktopAction::new(Kind::DrawPath) }
}

#[tokio::test(start_paused = true)]
async fn strokes_of_one_drawing_run_in_one_step() {
    let model = Model::script(vec![done(vec![stroke(100.0), stroke(200.0), stroke(300.0)])]);
    let (world, result) = world(model).on_action(|_, screen| screen.perceptual_hash = !screen.perceptual_hash).run("Draw").await;
    assert_eq!((result.end, result.steps), (TurnEnd::Succeeded, 1));
    assert_eq!(world.desktop.count(Kind::DrawPath), 3);
}

#[tokio::test(start_paused = true)]
async fn drawing_stops_when_another_app_comes_to_the_front() {
    let model = Model::script(vec![done(vec![stroke(100.0), stroke(200.0)]), say("Interrupted.", done(vec![]))]);
    let (world, result) = world(model).on_action(|_, screen| screen.frontmost_app_id = "org.kde.kate".into()).run("Draw").await;
    assert_eq!((result.steps, world.desktop.count(Kind::DrawPath)), (2, 1));
    assert!(result.outcomes[1].skipped_due_to_stale_frame);
}

// Streaming

#[tokio::test(start_paused = true)]
async fn a_streamed_action_starts_before_the_decision_is_complete_and_runs_once() {
    let (world, result) =
        world(Model::script(vec![done(vec![click(120.0, 200.0)])]).streaming().delay(ms(1_000))).run("Click once").await;
    assert_eq!(result.end, TurnEnd::Succeeded);
    assert_eq!(world.desktop.kinds(), [Kind::Click]);
    let first_action = world.engine.metrics().intent_to_first_action;
    assert!(first_action.count == 1 && first_action.max_ms < 1_000.0, "{first_action:?}");
}

#[tokio::test(start_paused = true)]
async fn risky_actions_do_not_start_while_the_decision_streams() {
    let world = world(Model::script(vec![done(vec![press("q", &[Modifier::MAIN_NAME])])]).streaming()).start();
    let turn = world.submit("Quit");
    let pending = world.confirmation().await;
    assert!(world.desktop.kinds().is_empty());
    world.engine.respond_to_confirmation(&pending.id, true);
    assert_eq!(turn.await.unwrap().end, TurnEnd::Succeeded);
    assert_eq!(world.desktop.kinds(), [Kind::PressKey]);
}

#[tokio::test(start_paused = true)]
async fn input_follows_the_pointer_and_is_delayed_when_none_moves() {
    for (glide, expected) in [(Some(ms(30)), vec!["glide:click", "arrived", "execute:click"]), (None, vec!["execute:click"])] {
        let started = tokio::time::Instant::now();
        let (world, _) = world(Model::script(vec![done(vec![click(120.0, 200.0)])])).glide(glide).run("Click").await;
        assert_eq!(world.desktop.log(), expected);
        assert_eq!(started.elapsed() >= ms(200), glide.is_none(), "the preview needs time only without a real pointer");
    }
}

#[tokio::test(start_paused = true)]
async fn the_model_hears_how_old_the_picture_is_and_waits_from_then_on() {
    for (thinking, waits) in [(0, true), (150, false)] {
        let model = Model::script(vec![check(vec![click(10.0, 10.0)]), check(vec![wait(100)]), done(vec![])]);
        let (world, result) = world(model.delay(ms(thinking))).run("Click it").await;
        assert_eq!(result.end, TurnEnd::Succeeded);
        let ages: Vec<_> = world.model.contexts.lock().unwrap().iter().map(|context| context.ms_since_last_action).collect();
        assert_eq!(ages[0], None);
        assert!(ages[1].unwrap() < 90.0, "{ages:?}");
        // Waiting is no action, so it makes the picture older. The time that the model took counts.
        assert!(ages[2].unwrap() >= 95.0, "{ages:?}");
        assert_eq!(world.desktop.count(Kind::Wait), usize::from(waits));
    }
}
