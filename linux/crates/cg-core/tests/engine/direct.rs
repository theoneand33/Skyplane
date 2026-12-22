//! Instructions that need no model.

use crate::support::*;
use cg_core::controls::{Control, Controls};
use cg_core::engine::TurnEnd;
use cg_core::key_chord::Modifier;
use cg_core::models::{DesktopActionKind as Kind, Rect2D, ScreenFrame};
use std::sync::Arc;

fn silent() -> Model {
    Model::answering(|_| panic!("the model was asked"))
}

#[tokio::test]
async fn a_spoken_shortcut_is_pressed_without_the_model() {
    let (world, result) =
        world(silent()).showing(in_app("Firefox", "org.mozilla.firefox")).run("Oye, nueva pestaña por favor").await;
    assert_eq!(result.end, TurnEnd::Succeeded);
    let pressed = &world.desktop.executed.lock().unwrap()[0].0;
    assert_eq!((pressed.key.as_deref(), pressed.modifiers.as_slice()), (Some("t"), &[Modifier::MAIN_NAME.to_owned()][..]));
}

#[tokio::test]
async fn a_search_on_the_page_types_once_the_field_is_open() {
    let setup = world(silent()).showing(in_app("Firefox", "org.mozilla.firefox"));
    let (world, result) =
        setup.on_action(|_, screen| screen.perceptual_hash ^= 0xFFFF_FFFF).run("Find \"Total due\" on this page").await;
    assert_eq!(result.end, TurnEnd::Succeeded);
    assert_eq!(world.desktop.kinds(), [Kind::PressKey, Kind::TypeText]);
    assert_eq!(world.desktop.executed.lock().unwrap()[1].0.text.as_deref(), Some("Total due"));
}

#[tokio::test]
async fn the_only_control_with_the_name_is_clicked_without_the_model() {
    let screen = with_controls(vec![
        control("frame", "Draft", 0.0, 0.0),
        control("push button", "Save", 100.0, 40.0),
        control("push button", "Save As…", 200.0, 40.0),
    ]);
    let (world, result) = world(silent()).showing(screen).run("Please click the Save button").await;
    assert_eq!((result.end, result.steps), (TurnEnd::Succeeded, 1));
    let (click, on) = world.desktop.executed.lock().unwrap()[0].clone();
    // The picture is as large as the screen here.
    assert_eq!((click.kind, on.image_width, click.x, click.y), (Kind::Click, 1440, Some(140.0), Some(52.0)));
}

#[tokio::test]
async fn a_label_that_is_not_clear_goes_to_the_model() {
    let save = || control("push button", "Save", 100.0, 40.0);
    let cases = [
        ("two of them", with_controls(vec![save(), control("link", "Save", 500.0, 40.0)])),
        ("a heading with the same words", with_controls(vec![save(), control("label", "Save", 500.0, 400.0)])),
        ("both readings exist", with_controls(vec![save(), control("push button", "Save button", 500.0, 40.0)])),
        ("covered or switched off", with_controls(vec![Control { is_reachable: false, ..save() }])),
        ("another kind", with_controls(vec![control("link", "Save", 100.0, 40.0)])),
        ("one says no place", with_controls(vec![save(), Control { place: None, ..save() }])),
        ("nothing to click", with_controls(vec![control("label", "Save", 100.0, 40.0)])),
        ("only a longer label", with_controls(vec![control("push button", "Save As…", 100.0, 40.0)])),
        ("outside the window", with_controls(vec![control("push button", "Save", 2000.0, 40.0)])),
        ("some controls are unknown", frame(1)),
    ];
    for (case, screen) in cases {
        let (world, _) = world(Model::script(vec![done(vec![])])).showing(screen).run("click the Save button").await;
        assert_eq!((world.model.calls(), world.desktop.kinds().len()), (1, 0), "{case}");
    }
}

#[test]
fn a_name_finds_only_what_it_says() {
    let labels = |controls: &[(&str, &str)]| {
        let place = |index: usize| (index as f64 * 100.0, 40.0);
        let made = controls.iter().enumerate().map(|(index, (role, label))| control(role, label, place(index).0, place(index).1));
        Controls { window: Rect2D::new(0.0, 0.0, 1440.0, 900.0), named: made.collect() }
    };
    let found = |controls: &[(&str, &str)], name: &str| labels(controls).only(name).map(|control| control.label.clone());
    let button = "push button";
    assert_eq!(found(&[(button, "Save As…")], "the \"Save as\" button").as_deref(), Some("Save As…"));
    assert_eq!(found(&[(button, "Añadir")], "el botón de anadir").as_deref(), Some("Añadir"));
    assert_eq!(found(&[("page tab", "Home")], "the Home tab").as_deref(), Some("Home"));
    assert_eq!(found(&[("link", "Enlace de pago")], "enlace de pago").as_deref(), Some("Enlace de pago"));
    assert_eq!(found(&[("link", "La Liga"), ("link", "Liga")], "La Liga"), None, "the article can be a part of the name");
    assert_eq!(found(&[("link", "Home")], "the Home tab"), None);
    assert_eq!(found(&[(button, "C++")], "C"), None);
}

#[tokio::test]
async fn a_control_that_moved_is_not_clicked() {
    let screen = with_controls(vec![control("push button", "Save", 100.0, 40.0)]);
    let setup = world(Model::script(vec![done(vec![])])).showing(screen).glide(Some(ms(60)));
    let world = setup.start();
    let turn = world.submit("click Save");
    until(|| !world.desktop.log().is_empty()).await;
    // Too small a change for the picture's fingerprint, and the pointer is already on its way.
    let moved = with_controls(vec![control("push button", "Save", 100.0, 90.0)]).controls;
    world.screen.change(|now| now.controls = moved);
    let result = turn.await.unwrap();
    assert!(world.desktop.kinds().is_empty(), "it clicked where the button had been");
    assert!(result.outcomes[0].skipped_due_to_stale_frame);
    assert_eq!(world.model.calls(), 1, "the model takes over");
}

#[tokio::test]
async fn a_label_click_keeps_to_the_safety_rules() {
    let button = |label: &str| with_controls(vec![control("push button", label, 100.0, 40.0)]);
    let world_of = |screen| world(silent()).showing(screen).start();

    let delete = world_of(button("Delete account"));
    let turn = delete.submit("click delete account");
    let pending = delete.confirmation().await;
    assert!(delete.desktop.kinds().is_empty(), "it has to ask first");
    delete.engine.respond_to_confirmation(&pending.id, false);
    assert_eq!(turn.await.unwrap().end, TurnEnd::Failed);
    assert!(delete.desktop.kinds().is_empty());

    let terminal = ScreenFrame { frontmost_app: "Konsole".into(), frontmost_app_id: "org.kde.konsole".into(), ..button("Paste") };
    let terminal = world_of(terminal);
    assert_eq!(terminal.submit("click Paste").await.unwrap().end, TurnEnd::Failed);
    assert!(terminal.desktop.kinds().is_empty());
}

#[tokio::test]
async fn a_scroll_needs_no_model_and_stays_in_the_front_window() {
    let window = Rect2D::new(200.0, 100.0, 400.0, 600.0);
    let screen = ScreenFrame { controls: Some(Arc::new(Controls { window, named: vec![] })), ..frame(1) };
    let (world, result) = world(silent()).showing(screen).run("scroll down").await;
    assert_eq!(result.end, TurnEnd::Succeeded);
    let scroll = &world.desktop.executed.lock().unwrap()[0].0;
    assert_eq!((scroll.kind, scroll.x, scroll.y, scroll.delta_y), (Kind::Scroll, Some(400.0), Some(400.0), Some(-420.0)));
}

#[tokio::test]
async fn shortcuts_keep_to_the_safety_rules() {
    let (world, result) = world(silent()).showing(in_app("Konsole", "org.kde.konsole")).run("copy").await;
    assert_eq!(result.end, TurnEnd::Failed);
    assert!(world.desktop.kinds().is_empty(), "Ctrl+C would stop the program in the terminal");
}
