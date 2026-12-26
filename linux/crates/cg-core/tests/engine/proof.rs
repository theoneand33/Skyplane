//! An answer that calls its actions the last ones: when the turn ends there, and when the model looks again.

use crate::support::*;
use cg_core::controls::{Control, Controls};
use cg_core::engine::TurnEnd;
use cg_core::models::{DesktopAction, DesktopActionKind as Kind, Field, ModelDecision, ScreenFrame};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

/// `actions` are the last ones, if they take effect.
fn last(actions: Vec<DesktopAction>) -> ModelDecision {
    ModelDecision { done: true, ..check(actions) }
}

fn search() -> Option<Field> {
    field("Search", 100.0, 100.0)
}

fn click_search() -> DesktopAction {
    click(140.0, 112.0)
}

fn click_bold() -> DesktopAction {
    click(740.0, 112.0)
}

fn click_italic() -> DesktopAction {
    click(840.0, 112.0)
}

/// The form with two buttons that stay pressed.
fn shown(focused: Option<Field>) -> ScreenFrame {
    let mut screen = form(focused);
    let toggle = |label, x| Control { is_on: Some(false), ..control("toggle button", label, x, 100.0) };
    change_controls(&mut screen, |named| named.extend([toggle("Bold", 700.0), toggle("Italic", 800.0)]));
    screen
}

fn change_controls(screen: &mut ScreenFrame, change: impl FnOnce(&mut Vec<Control>)) {
    let mut controls = Controls::clone(screen.controls.as_ref().unwrap());
    change(&mut controls.named);
    screen.controls = Some(Arc::new(controls));
}

/// What a working application does.
fn answers(action: &DesktopAction, screen: &mut ScreenFrame) {
    if let Some(text) = &action.text {
        write(screen, text);
    }
    let Some(at) = action.start() else { return };
    if at.x < 200.0 {
        screen.ground.as_mut().unwrap().field = search();
    }
    change_controls(screen, |named| {
        for control in named.iter_mut().filter(|control| control.place.unwrap().contains(at)) {
            control.is_on = control.is_on.map(|is_on| !is_on);
        }
    });
}

/// Adds `text` to the field that has the keyboard.
fn write(screen: &mut ScreenFrame, text: &str) {
    let field = screen.ground.as_mut().unwrap().field.as_mut().unwrap();
    field.text.as_mut().unwrap().push_str(text);
}

type Effect = fn(&DesktopAction, &mut ScreenFrame);

/// How often the model was asked, if it calls the first answer the last and then only looks.
async fn asked(shown: ScreenFrame, actions: Vec<DesktopAction>, effect: Effect) -> usize {
    let mut calls = Vec::new();
    // Also if the actions run while the answer is still being written.
    for streams in [false, true] {
        let count = actions.len();
        let model = Model::script(vec![last(actions.clone()), done(vec![])]);
        let model = if streams { model.streaming() } else { model };
        let (world, result) = world(model).showing(shown.clone()).on_action(effect).run("Do it").await;
        assert_eq!((result.end, world.desktop.kinds().len()), (TurnEnd::Succeeded, count));
        calls.push(world.model.calls());
    }
    assert_eq!(calls[0], calls[1]);
    calls[0]
}

#[tokio::test(start_paused = true)]
async fn actions_whose_effect_can_be_read_end_the_turn() {
    let last_answers: [Vec<DesktopAction>; 4] = [
        vec![click_bold()],
        vec![click_bold(), click_italic()],
        vec![click_search(), type_text("report")],
        vec![click_search(), type_text("report"), click_bold()],
    ];
    for actions in last_answers {
        let kinds: Vec<_> = actions.iter().map(|action| action.kind).collect();
        assert_eq!(asked(shown(None), actions, answers).await, 1, "{kinds:?}");
    }
}

/// A control called by its name can have been there all along, which says nothing about the step before it.
#[tokio::test(start_paused = true)]
async fn a_name_proves_the_step_before_only_if_that_brought_it_up() {
    let bold = || DesktopAction { named: Some("Bold".into()), reason: "Choose it".into(), ..DesktopAction::new(Kind::Click) };
    let loses_text: Effect = |action, screen| {
        if action.text.is_none() {
            answers(action, screen);
        }
    };
    let typed_first = || vec![type_text("report"), bold()];
    assert_eq!(asked(shown(search()), typed_first(), answers).await, 1, "the text is there");
    assert_eq!(asked(shown(search()), typed_first(), loses_text).await, 2, "the text is lost");

    let opens: Effect = |action, screen| {
        if action.start().is_some_and(|at| at.x < 600.0) {
            *screen = ScreenFrame { ax_summary: "Format".into(), ..shown(None) };
        } else {
            answers(action, screen);
        }
    };
    assert_eq!(asked(form(None), vec![click(540.0, 112.0), bold()], opens).await, 1, "the click brought it up");
}

/// An error message is a change as well.
#[tokio::test(start_paused = true)]
async fn a_change_alone_proves_nothing() {
    let complains: Effect = |action, screen| {
        if action.start().is_some_and(|at| at.x < 200.0) {
            screen.ground.as_mut().unwrap().field = search();
        }
        screen.ax_summary.push_str("\n[1] label \"Could not save the report\"");
        screen.perceptual_hash = !0;
    };
    for actions in [
        vec![click(540.0, 112.0)],
        vec![click_bold()],
        vec![scroll()],
        vec![press("Return", &[])],
        vec![open_app("Notes")],
        vec![click_search(), type_text("report")],
    ] {
        let kinds: Vec<_> = actions.iter().map(|action| action.kind).collect();
        assert_eq!(asked(shown(None), actions, complains).await, 2, "{kinds:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn the_model_looks_again_where_something_else_came_up() {
    let cases: [(&str, Effect); 5] = [
        ("nothing changed", |_, _| {}),
        ("a dialog opened", |action, screen| {
            answers(action, screen);
            screen.ground.as_mut().unwrap().popups = 1;
        }),
        ("another window came to the front", |action, screen| {
            answers(action, screen);
            screen.ground.as_mut().unwrap().window = "2".into();
        }),
        ("the front window is not known", |action, screen| {
            answers(action, screen);
            screen.ground = None;
        }),
        ("the window could not be read", |_, screen| {
            screen.controls = None;
            screen.ax_summary.clear();
        }),
    ];
    for (what, effect) in cases {
        assert_eq!(asked(shown(None), vec![click_bold()], effect).await, 2, "{what}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_text_counts_only_if_it_is_what_the_field_has_in_it() {
    let shortens: Effect = |_, screen| write(screen, "repo");
    let completes: Effect = |_, screen| write(screen, "reports of last year");
    let hides: Effect = |_, screen| screen.ground.as_mut().unwrap().field.as_mut().unwrap().text = None;
    let loses_the_keyboard: Effect = |action, screen| {
        answers(action, screen);
        screen.ground.as_mut().unwrap().field = None;
    };
    for (effect, calls) in [(answers as Effect, 1), (shortens, 2), (completes, 2), (hides, 2), (loses_the_keyboard, 2)] {
        assert_eq!(asked(shown(search()), vec![type_text("report")], effect).await, calls);
    }
    // It was sent off as well, and nothing tells what came of that.
    assert_eq!(asked(shown(search()), vec![type_text("report\n")], |_, screen| write(screen, "report")).await, 2);
    // The line break is in the text, however the system writes it.
    let breaks_the_line: Effect = |_, screen| write(screen, "Dear Ada,\r\nthank you");
    assert_eq!(asked(shown(search()), vec![type_text("Dear Ada,\nthank you")], breaks_the_line).await, 1);
    let replaces_what_was_selected: Effect = |_, screen| {
        screen.ground.as_mut().unwrap().field.as_mut().unwrap().text = Some("the new report".into());
    };
    let mut selected = shown(search());
    write(&mut selected, "the old report");
    assert_eq!(asked(selected, vec![type_text("new")], replaces_what_was_selected).await, 1);
    // It was there before.
    let mut screen = shown(search());
    answers(&type_text("report"), &mut screen);
    assert_eq!(asked(screen, vec![type_text("report")], |_, _| {}).await, 2);
}

/// How often the model was asked, and how long that took, if it foretold that a click shows `words`.
async fn foretold(words: &str, on: ScreenFrame, effect: Effect, answers_after: Duration) -> (usize, Duration) {
    let answer = ModelDecision { shows: Some(words.into()), ..last(vec![click(540.0, 112.0)]) };
    let model = Model::script(vec![answer, done(vec![])]);
    let world = world(model).showing(on).start();
    let turn = world.submit("Do it");
    until(|| !world.desktop.kinds().is_empty()).await;
    let began = Instant::now();
    tokio::time::sleep(answers_after).await;
    world.screen.change(|screen| effect(&click(540.0, 112.0), screen));
    assert_eq!(turn.await.unwrap().end, TurnEnd::Succeeded);
    (world.model.calls(), began.elapsed())
}

#[tokio::test(start_paused = true)]
async fn words_that_the_model_foretold_end_the_turn_when_they_come_up() {
    let title: Effect = |_, screen| screen.window_title = "Quarterly report – Search".into();
    let label: Effect = |_, screen| change_controls(screen, |named| named.push(control("heading", "Results", 300.0, 300.0)));
    let app: Effect = |_, screen| screen.frontmost_app = "Files".into();
    for (words, effect) in [("quarterly report", title), ("Results", label), ("Files", app)] {
        // Also if the application takes its time.
        for after in [ms(0), ms(700)] {
            let (calls, took) = foretold(words, shown(None), effect, after).await;
            assert_eq!(calls, 1, "{words}");
            assert!(took < after + ms(400), "{words}: {took:?}");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn foretold_words_count_only_where_they_mean_it() {
    let error: Effect = |_, screen| {
        change_controls(screen, |named| named.push(control("label", "Could not load Results", 300.0, 300.0)));
        screen.ax_summary.push_str("\n[1] label \"Could not load Results\"");
    };
    let title: Effect = |_, screen| screen.window_title = "Results".into();
    let mut titled = shown(None);
    title(&click_bold(), &mut titled);
    let other: Effect = |_, screen| screen.ax_summary.push_str("\n[1] label \"Something else\"");
    let unreadable: Effect = |_, screen| {
        screen.controls = None;
        screen.ax_summary = "Nothing to read".into();
    };
    for (what, on, effect) in [
        ("an error message", shown(None), error),
        ("a title that was there before", titled, other),
        ("nothing to read", shown(None), unreadable),
    ] {
        let (calls, took) = foretold("Results", on, effect, ms(0)).await;
        assert_eq!(calls, 2, "{what}");
        assert!(took < ms(1_500), "the model is asked once the screen stays as it is: {took:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn an_action_that_did_not_run_leaves_the_answer_open() {
    let model = Model::script(vec![last(vec![open_app("Notes"), type_text("Agenda")]), last(vec![type_text("Agenda")])]);
    let (world, result) = world(model).showing(shown(search())).on_action(answers).run("Write the agenda").await;
    assert_eq!((result.end, world.model.calls()), (TurnEnd::Succeeded, 2));
    assert_eq!(world.desktop.kinds(), [Kind::OpenApp, Kind::TypeText]);
}

#[tokio::test(start_paused = true)]
async fn what_the_user_had_to_allow_is_looked_at() {
    let delete = DesktopAction { reason: "Delete the file".into(), ..click_bold() };
    let model = Model::script(vec![last(vec![delete]), done(vec![])]);
    let world = world(model).showing(shown(None)).on_action(answers).start();
    let turn = world.submit("Get rid of it");
    let pending = world.confirmation().await;
    world.engine.respond_to_confirmation(&pending.id, true);
    assert_eq!((turn.await.unwrap().end, world.model.calls()), (TurnEnd::Succeeded, 2));
}
