//! Instructions that need no model.

use crate::support::*;
use cg_core::controls::{Control, Controls, Page};
use cg_core::engine::TurnEnd;
use cg_core::key_chord::{KeyChord, Modifier};
use cg_core::models::{ActionOutcome, DesktopActionKind as Kind, Rect2D, ScreenFrame};
use cg_core::ports::{DesktopError, Installed};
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
async fn named_keys_are_pressed_without_the_model() {
    let (world, result) = world(silent()).showing(in_app("Firefox", "org.mozilla.firefox")).run("press ctrl shift T").await;
    assert_eq!((result.end, result.steps), (TurnEnd::Succeeded, 1));
    let pressed = &world.desktop.executed.lock().unwrap()[0].0;
    let chord = KeyChord::parse(pressed.key.as_deref().unwrap(), &pressed.modifiers);
    assert_eq!(chord, Some(KeyChord { key: "t".into(), modifiers: [Modifier::Ctrl, Modifier::Shift].into() }));
}

#[tokio::test]
async fn named_keys_keep_to_the_safety_rules() {
    let files = world(silent()).showing(in_app("Dolphin", "org.kde.dolphin")).start();
    let turn = files.submit("press command backspace");
    let pending = files.confirmation().await;
    files.engine.respond_to_confirmation(&pending.id, false);
    assert_eq!(turn.await.unwrap().end, TurnEnd::Failed);
    assert!(files.desktop.kinds().is_empty(), "it can move files to the trash");

    let (terminal, result) = world(silent()).showing(in_app("Konsole", "org.kde.konsole")).run("press enter").await;
    assert_eq!(result.end, TurnEnd::Failed);
    assert!(terminal.desktop.kinds().is_empty());
}

#[tokio::test]
async fn keys_that_may_be_a_button_go_to_the_model() {
    let (world, _) = world(Model::script(vec![done(vec![])])).run("press delete").await;
    assert_eq!((world.model.calls(), world.desktop.kinds()), (1, vec![]));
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
        ("the controls are unknown", frame(1)),
        ("some controls are unknown", partly_read(with_controls(vec![save()]), 1)),
        ("a page can have another", {
            let mut controls = Controls::clone(&with_controls(vec![save()]).controls.unwrap());
            controls.page = Some(Page::default());
            ScreenFrame { controls: Some(controls.into()), ..frame(1) }
        }),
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
        Controls {
            window: Rect2D::new(0.0, 0.0, 1440.0, 900.0),
            named: made.collect(),
            unread: 0,
            page: None,
            scroll_areas: Vec::new(),
            shows_web: false,
        }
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
    let screen = ScreenFrame {
        controls: Some(Arc::new(Controls {
            window,
            named: vec![],
            unread: 0,
            page: None,
            scroll_areas: Vec::new(),
            shows_web: false,
        })),
        ..frame(1)
    };
    let (world, result) = world(silent()).showing(screen).run("scroll down").await;
    assert_eq!(result.end, TurnEnd::Succeeded);
    let scroll = &world.desktop.executed.lock().unwrap()[0].0;
    assert_eq!((scroll.kind, scroll.x, scroll.y, scroll.delta_y), (Kind::Scroll, Some(400.0), Some(400.0), Some(-300.0)));
}

#[tokio::test]
async fn shortcuts_keep_to_the_safety_rules() {
    let (world, result) = world(silent()).showing(in_app("Konsole", "org.kde.konsole")).run("copy").await;
    assert_eq!(result.end, TurnEnd::Failed);
    assert!(world.desktop.kinds().is_empty(), "Ctrl+C would stop the program in the terminal");
}

fn apps(name: &str) -> Installed {
    match name {
        "chrome" => Installed::One("Google Chrome".into()),
        "Dolphin" => Installed::One("Dolphin".into()),
        "KeePass" => Installed::One("KeePassXC".into()),
        "draw.io" => Installed::One("draw.io".into()),
        "Google" | "Writer" => Installed::Unclear,
        _ => Installed::None,
    }
}

fn opened(world: &World) -> Vec<(Kind, String)> {
    let executed = world.desktop.executed.lock().unwrap();
    executed.iter().map(|(action, _)| (action.kind, action.app_name.clone().unwrap_or_default())).collect()
}

#[tokio::test]
async fn applications_and_websites_open_without_the_model() {
    for (said, kind, name) in [
        ("open chrome", Kind::OpenApp, "Google Chrome"),
        ("switch to Dolphin", Kind::FocusApp, "Dolphin"),
        ("Abre YouTube, por favor", Kind::OpenApp, "https://www.youtube.com"),
        ("go to github.com", Kind::OpenApp, "https://github.com"),
        ("open github.com", Kind::OpenApp, "https://github.com"),
        ("open example.com", Kind::OpenApp, "https://example.com"),
        ("go to example.com/Some/Page", Kind::OpenApp, "https://example.com/Some/Page"),
        ("open draw.io", Kind::OpenApp, "draw.io"),
        ("go to Google", Kind::OpenApp, "https://www.google.com"),
    ] {
        let (world, result) = world(silent()).installed(apps).run(said).await;
        assert_eq!((result.end, opened(&world)), (TurnEnd::Succeeded, vec![(kind, name.to_owned())]), "{said}");
    }
}

#[tokio::test]
async fn a_name_that_is_not_clear_goes_to_the_model() {
    for said in [
        "open Google",
        "open Writer",
        "open Photoshop",
        "switch to YouTube",
        "open settings",
        "open notes.md",
        "open Dolphin and paste this",
    ] {
        let (world, _) = world(Model::script(vec![done(vec![])])).installed(apps).run(said).await;
        assert_eq!((world.model.calls(), opened(&world)), (1, vec![]), "{said}");
    }
}

#[tokio::test]
async fn an_address_that_the_safety_rules_would_block_goes_to_the_model() {
    for said in ["go to github.com/settings/password", "open example.com/reset-password", "open bitwarden.com"] {
        let (world, result) = world(Model::script(vec![done(vec![])])).installed(apps).run(said).await;
        assert_eq!((result.end, world.model.calls(), opened(&world)), (TurnEnd::Succeeded, 1, vec![]), "{said}");
    }
}

#[tokio::test]
async fn the_model_goes_on_after_something_was_opened() {
    let setup = world(Model::script(vec![done(vec![type_text("cats")])])).installed(apps);
    let (world, result) = setup
        .on_action(|action, screen| {
            if action.kind == Kind::OpenApp {
                screen.frontmost_app = "Google Chrome".into();
            }
        })
        .run("open chrome and search for cats")
        .await;
    assert_eq!(result.end, TurnEnd::Succeeded);
    assert_eq!(world.desktop.kinds(), [Kind::OpenApp, Kind::TypeText]);
    let contexts = world.model.contexts.lock().unwrap();
    assert_eq!((contexts.len(), contexts[0].frame.frontmost_app.as_str()), (1, "Google Chrome"));
    assert_eq!(contexts[0].user_instruction, "open chrome and search for cats");
    assert_eq!(contexts[0].previous_outcomes.len(), 1);
}

#[tokio::test]
async fn the_model_takes_over_when_nothing_opened() {
    let setup = world(Model::script(vec![done(vec![])])).installed(apps).outcome(|action| match action.kind {
        Kind::OpenApp => Err(DesktopError::Failed("It did not come to the front".into())),
        _ => Ok(ActionOutcome::success(action, "ok")),
    });
    let (world, _) = setup.run("open chrome").await;
    assert_eq!((world.model.calls(), world.desktop.kinds()), (1, vec![Kind::OpenApp]));
}

#[tokio::test]
async fn opening_keeps_to_the_safety_rules() {
    let (world, result) = world(silent()).installed(apps).run("open KeePass").await;
    assert_eq!((result.end, opened(&world)), (TurnEnd::Failed, vec![]));
}
