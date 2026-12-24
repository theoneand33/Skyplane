//! An answer that calls its actions the last ones: when the turn ends there, and when the model looks again.

use crate::support::*;
use cg_core::controls::{Control, Controls};
use cg_core::engine::TurnEnd;
use cg_core::models::{DesktopAction, DesktopActionKind as Kind, Field, ModelDecision, ScreenFrame};
use cg_core::routines::{Routine, Step};
use std::sync::Arc;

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
        screen.ax_summary.push_str(&format!("\n[1] entry \"Search\" val=\"{text}\""));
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

#[tokio::test]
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

/// An error message is a change as well.
#[tokio::test]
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

#[tokio::test]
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

#[tokio::test]
async fn a_text_counts_only_if_it_is_what_the_field_has_in_it() {
    let shortens: Effect = |_, screen| screen.ax_summary.push_str("\n[1] entry \"Search\" val=\"repo\"");
    let loses_the_keyboard: Effect = |action, screen| {
        answers(action, screen);
        screen.ground.as_mut().unwrap().field = None;
    };
    for (effect, calls) in [(answers as Effect, 1), (shortens, 2), (loses_the_keyboard, 2)] {
        assert_eq!(asked(shown(search()), vec![type_text("report")], effect).await, calls);
    }
    // The outline shows only the beginning, so nobody can tell whether the end is missing.
    let shows_the_beginning: Effect = |action, screen| {
        let start: String = action.text.as_deref().unwrap_or_default().chars().take(50).collect();
        screen.ax_summary.push_str(&format!("\n[1] entry \"Search\" val=\"{start}\""));
    };
    for (length, calls) in [(49, 1), (50, 2), (80, 2)] {
        assert_eq!(asked(shown(search()), vec![type_text(&"a".repeat(length))], shows_the_beginning).await, calls, "{length}");
    }
    // It was sent off as well, and nothing tells what came of that.
    let keeps_the_text: Effect = |_, screen| screen.ax_summary.push_str("\n[1] entry \"Search\" val=\"report\"");
    assert_eq!(asked(shown(search()), vec![type_text("report\n")], keeps_the_text).await, 2);
    // It was there before.
    let mut screen = shown(search());
    answers(&type_text("report"), &mut screen);
    assert_eq!(asked(screen, vec![type_text("report")], |_, _| {}).await, 2);
}

#[tokio::test]
async fn an_action_that_did_not_run_leaves_the_answer_open() {
    let model = Model::script(vec![last(vec![open_app("Notes"), type_text("Agenda")]), last(vec![type_text("Agenda")])]);
    let (world, result) = world(model).showing(shown(search())).on_action(answers).run("Write the agenda").await;
    assert_eq!((result.end, world.model.calls()), (TurnEnd::Succeeded, 2));
    assert_eq!(world.desktop.kinds(), [Kind::OpenApp, Kind::TypeText]);
}

#[tokio::test]
async fn what_the_user_had_to_allow_is_looked_at() {
    let delete = DesktopAction { reason: "Delete the file".into(), ..click_bold() };
    let model = Model::script(vec![last(vec![delete]), done(vec![])]);
    let world = world(model).showing(shown(None)).on_action(answers).start();
    let turn = world.submit("Get rid of it");
    let pending = world.confirmation().await;
    world.engine.respond_to_confirmation(&pending.id, true);
    assert_eq!((turn.await.unwrap().end, world.model.calls()), (TurnEnd::Succeeded, 2));
}

#[tokio::test]
async fn what_came_before_a_routine_proves_nothing_about_it() {
    let model = Model::answering(|context| {
        Ok(match (context.user_instruction.as_str(), context.previous_outcomes.is_empty()) {
            ("Make it italic", _) => last(vec![click_italic()]),
            (_, true) => {
                let run = DesktopAction { text: Some("Slant".into()), ..DesktopAction::new(Kind::RunRoutine) };
                last(vec![click_bold(), run])
            }
            _ => done(vec![]),
        })
    });
    let world = world(model).showing(shown(None)).on_action(answers).start();
    let step = Step { instruction: "Make it italic".into(), actions: vec![] };
    Routine { name: "Slant".into(), steps: vec![step] }.save(&world.memory).unwrap();
    assert_eq!(world.engine.submit("Do it", None).await.end, TurnEnd::Succeeded);
    assert_eq!(world.desktop.kinds(), [Kind::Click; 2]);
    // Once for the instruction, once for the step, which its switch proves, and once to look at the result.
    assert_eq!(world.model.calls(), 3);
}
