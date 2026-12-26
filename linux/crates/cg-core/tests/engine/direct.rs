//! Instructions that need no model.

use crate::support::*;
use cg_core::controls::{Control, Controls, Page};
use cg_core::engine::TurnEnd;
use cg_core::key_chord::{KeyChord, Modifier};
use cg_core::models::{ActionOutcome, DesktopActionKind as Kind, Field, Ground, Rect2D, ScreenFrame};
use cg_core::ports::{DesktopError, Installed};
use std::sync::Arc;

fn silent() -> Model {
    Model::answering(|_| panic!("the model was asked"))
}

#[tokio::test(start_paused = true)]
async fn a_spoken_shortcut_is_pressed_without_the_model() {
    let (world, result) =
        world(silent()).showing(in_app("Firefox", "org.mozilla.firefox")).run("Oye, nueva pestaña por favor").await;
    assert_eq!(result.end, TurnEnd::Succeeded);
    let pressed = &world.desktop.executed.lock().unwrap()[0].0;
    assert_eq!((pressed.key.as_deref(), pressed.modifiers.as_slice()), (Some("t"), &[Modifier::MAIN_NAME.to_owned()][..]));
}

#[tokio::test(start_paused = true)]
async fn named_keys_are_pressed_without_the_model() {
    let (world, result) = world(silent()).showing(in_app("Firefox", "org.mozilla.firefox")).run("press ctrl shift T").await;
    assert_eq!((result.end, result.steps), (TurnEnd::Succeeded, 1));
    let pressed = &world.desktop.executed.lock().unwrap()[0].0;
    let chord = KeyChord::parse(pressed.key.as_deref().unwrap(), &pressed.modifiers);
    assert_eq!(chord, Some(KeyChord { key: "t".into(), modifiers: [Modifier::Ctrl, Modifier::Shift].into() }));
}

#[tokio::test(start_paused = true)]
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

#[tokio::test(start_paused = true)]
async fn keys_that_may_be_a_button_go_to_the_model() {
    let (world, _) = world(Model::script(vec![done(vec![])])).run("press delete").await;
    assert_eq!((world.model.calls(), world.desktop.kinds()), (1, vec![]));
}

#[tokio::test(start_paused = true)]
async fn a_search_on_the_page_types_once_the_field_is_open() {
    let setup = world(silent()).showing(in_app("Firefox", "org.mozilla.firefox"));
    let (world, result) =
        setup.on_action(|_, screen| screen.perceptual_hash ^= 0xFFFF_FFFF).run("Find \"Total due\" on this page").await;
    assert_eq!(result.end, TurnEnd::Succeeded);
    assert_eq!(world.desktop.kinds(), [Kind::PressKey, Kind::TypeText]);
    assert_eq!(world.desktop.executed.lock().unwrap()[1].0.text.as_deref(), Some("Total due"));
}

#[tokio::test(start_paused = true)]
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

#[tokio::test(start_paused = true)]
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

#[tokio::test(start_paused = true)]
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

#[tokio::test(start_paused = true)]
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

#[tokio::test(start_paused = true)]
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

#[tokio::test(start_paused = true)]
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

#[tokio::test(start_paused = true)]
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
        ("go to YouTube and search for cats", Kind::OpenApp, "https://www.youtube.com/results?search_query=cats"),
    ] {
        let (world, result) = world(silent()).installed(apps).run(said).await;
        assert_eq!((result.end, opened(&world)), (TurnEnd::Succeeded, vec![(kind, name.to_owned())]), "{said}");
    }
}

#[tokio::test(start_paused = true)]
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

#[tokio::test(start_paused = true)]
async fn an_address_that_the_safety_rules_would_block_goes_to_the_model() {
    for said in
        ["go to github.com/settings/password", "open example.com/reset-password", "open bitwarden.com", "google password manager"]
    {
        let (world, result) = world(Model::script(vec![done(vec![])])).installed(apps).run(said).await;
        assert_eq!((result.end, world.model.calls(), opened(&world)), (TurnEnd::Succeeded, 1, vec![]), "{said}");
    }
}

#[tokio::test(start_paused = true)]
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

#[tokio::test(start_paused = true)]
async fn the_model_takes_over_when_nothing_opened() {
    let setup = world(Model::script(vec![done(vec![])])).installed(apps).outcome(|action| match action.kind {
        Kind::OpenApp => Err(DesktopError::Failed("It did not come to the front".into())),
        _ => Ok(ActionOutcome::success(action, "ok")),
    });
    let (world, _) = setup.run("open chrome").await;
    assert_eq!((world.model.calls(), world.desktop.kinds()), (1, vec![Kind::OpenApp]));
}

#[tokio::test(start_paused = true)]
async fn opening_keeps_to_the_safety_rules() {
    let (world, result) = world(silent()).installed(apps).run("open KeePass").await;
    assert_eq!((result.end, opened(&world)), (TurnEnd::Failed, vec![]));
}

// Several steps that need no model

#[tokio::test(start_paused = true)]
async fn steps_that_name_everything_need_no_model() {
    // The menu "Format" opens and closes, and the search field takes the keyboard.
    let bar = || {
        vec![
            control("menu", "Format", 100.0, 40.0),
            control("push button", "Save", 200.0, 40.0),
            control("push button", "Bold", 300.0, 40.0),
            control("entry", "Search", 400.0, 40.0),
        ]
    };
    let ground = |popups, field| Some(Ground { window: "1".into(), popups, lists: 0, field });
    let shown = move |popups: usize, field: Option<Field>| {
        let menu = (popups > 0).then(|| control("menu item", "Two columns", 100.0, 80.0));
        ScreenFrame { ground: ground(popups, field), ..with_controls(bar().into_iter().chain(menu).collect()) }
    };
    let apply = move |action: &cg_core::models::DesktopAction, screen: &mut ScreenFrame| match action.start() {
        Some(at) if at.y > 80.0 => *screen = shown(0, None),
        Some(at) if at.x < 200.0 => *screen = shown(1, None),
        Some(at) if at.x > 400.0 => *screen = shown(0, field("Search", 400.0, 40.0)),
        _ => {}
    };
    for (said, wanted) in [
        ("click Save, then click Bold", vec![Kind::Click, Kind::Click]),
        ("click Format and click two columns", vec![Kind::Click, Kind::Click]),
        ("click the search field, type report and press enter", vec![Kind::Click, Kind::TypeText, Kind::PressKey]),
        ("click Format, then click Two columns, then click Save", vec![Kind::Click; 3]),
    ] {
        let (world, result) = world(silent()).showing(shown(0, None)).on_action(apply).run(said).await;
        assert_eq!((result.end, world.desktop.kinds()), (TurnEnd::Succeeded, wanted), "{said}: {:?}", result.outcomes);
    }
}

#[tokio::test(start_paused = true)]
async fn the_model_goes_on_where_a_step_does_not_work_out() {
    let model = Model::script(vec![say("Seen.", done(vec![]))]);
    let screen = with_controls(vec![control("push button", "Save", 100.0, 40.0)]);
    let (world, result) = world(model).showing(screen).run("click Save, then click Bold").await;
    assert_eq!((result.end, world.desktop.kinds()), (TurnEnd::Succeeded, vec![Kind::Click]));
    let contexts = world.model.contexts.lock().unwrap();
    let told: Vec<_> = contexts[0].previous_outcomes.iter().map(|outcome| outcome.succeeded).collect();
    assert_eq!(told, [true, false], "it hears what was done");
}

#[tokio::test(start_paused = true)]
async fn a_text_is_only_typed_where_a_field_has_the_keyboard() {
    for (focused, calls) in [(field("Search", 100.0, 100.0), 0), (None, 1)] {
        let (world, _) = world(Model::script(vec![done(vec![])])).showing(form(focused)).run("type quarterly report").await;
        assert_eq!((world.model.calls(), world.desktop.typed().is_empty()), (calls, calls == 1));
    }
}

/// The city field has the keyboard until the click brings up another one.
#[tokio::test(start_paused = true)]
async fn a_named_text_waits_for_the_field_that_the_click_brings_up() {
    for (comes, typed) in [(true, "hello"), (false, "")] {
        let model = Model::script(vec![done(vec![])]);
        let world = world(model).showing(form(field("City", 300.0, 100.0))).start();
        let turn = world.submit("click Go, then type hello and press enter");
        until(|| !world.desktop.kinds().is_empty()).await;
        tokio::time::sleep(ms(500)).await;
        assert_eq!(world.desktop.typed(), "", "the city field was not meant");
        if comes {
            world.screen.change(|screen| screen.ground.as_mut().unwrap().field = field("Message", 100.0, 300.0));
        }
        turn.await.unwrap();
        assert_eq!((world.desktop.typed().as_str(), world.model.calls()), (typed, usize::from(!comes)));
    }
}

/// The dialog that "Export" opens has an "OK", as the window behind it does.
#[tokio::test(start_paused = true)]
async fn a_step_for_a_dialog_waits_until_it_is_open() {
    let ok = |x| control("push button", "OK", x, 40.0);
    let shown = |popups, buttons: Vec<Control>| ScreenFrame {
        ground: Some(Ground { window: "1".into(), popups, lists: 0, field: None }),
        ..with_controls(buttons)
    };
    let window = || vec![control("push button", "Export", 100.0, 40.0), ok(300.0)];
    for (said, wanted) in [("click Export, then click OK", Kind::Click), ("click Export and press enter", Kind::PressKey)] {
        let world = world(silent()).showing(shown(0, window())).start();
        let turn = world.submit(said);
        until(|| !world.desktop.kinds().is_empty()).await;
        tokio::time::sleep(ms(600)).await;
        assert_eq!(world.desktop.kinds(), [Kind::Click], "{said}: the dialog is not there yet");
        world.screen.change(|screen| *screen = shown(1, window().into_iter().chain([ok(700.0)]).collect()));
        turn.await.unwrap();
        assert_eq!(world.desktop.kinds(), [Kind::Click, wanted], "{said}");
        let (last, on) = world.desktop.executed.lock().unwrap()[1].clone();
        assert_eq!(on.ground.unwrap().popups, 1, "{said}");
        assert!(last.x.is_none_or(|x| x > 700.0), "{said}: the one in the dialog is meant");
    }
}

#[tokio::test(start_paused = true)]
async fn a_key_is_not_pressed_where_the_step_before_did_nothing() {
    for said in ["click Export and press enter", "open chrome and press control W"] {
        let screen = with_controls(vec![control("push button", "Export", 100.0, 40.0)]);
        let (world, _) = world(Model::script(vec![done(vec![])])).installed(apps).showing(screen).run(said).await;
        assert_eq!((world.desktop.kinds().len(), world.model.calls()), (1, 1), "{said}");
    }
}

/// What was in front before must not scroll while the application or the page is slow to come.
#[tokio::test(start_paused = true)]
async fn a_scroll_after_another_step_is_left_to_the_model() {
    let export = || with_controls(vec![control("push button", "Export", 100.0, 40.0)]);
    for (said, first) in [("open chrome and scroll down", Kind::OpenApp), ("click Export, then scroll down", Kind::Click)] {
        let model = Model::script(vec![done(vec![])]);
        let (world, result) = world(model).installed(apps).showing(export()).run(said).await;
        assert_eq!((result.end, world.desktop.kinds(), world.model.calls()), (TurnEnd::Succeeded, vec![first], 1), "{said}");
    }
    let (world, _) = world(silent()).showing(export()).run("scroll down, then click Export").await;
    assert_eq!(world.desktop.kinds(), [Kind::Scroll, Kind::Click], "the first step is on the screen that is there");
}

#[tokio::test(start_paused = true)]
async fn a_key_after_a_text_is_only_pressed_where_the_text_is() {
    let changes: [fn(&mut ScreenFrame); 3] = [
        |screen| screen.ground.as_mut().unwrap().window = "2".into(),
        |screen| screen.ground.as_mut().unwrap().popups = 1,
        |screen| screen.ground.as_mut().unwrap().lists = 1,
    ];
    for change in changes {
        let setup = world(Model::script(vec![done(vec![])])).showing(form(field("Search", 100.0, 100.0)));
        let setup = setup.on_action(move |action, screen| {
            if action.kind == Kind::TypeText {
                change(screen)
            }
        });
        let (world, _) = setup.run("type report and press enter").await;
        assert_eq!((world.desktop.kinds(), world.model.calls()), (vec![Kind::TypeText], 1));
    }
}

#[tokio::test(start_paused = true)]
async fn a_search_on_the_page_that_is_one_step_of_several_is_not_typed_with_the_rest() {
    let find = |action: &cg_core::models::DesktopAction, screen: &mut ScreenFrame| {
        if action.kind == Kind::PressKey {
            screen.ground.as_mut().unwrap().field = field("Find", 600.0, 40.0);
        }
    };
    let setup = world(Model::script(vec![done(vec![])])).showing(form(None)).on_action(find);
    let (world, _) = setup.run("search this page for invoice then click Next").await;
    assert_eq!((world.desktop.typed().as_str(), world.model.calls()), ("invoice", 1));
}

#[tokio::test(start_paused = true)]
async fn a_button_whose_name_sounds_like_two_steps_is_one() {
    let screen =
        with_controls(vec![control("push button", "Cut and press Enter", 100.0, 40.0), control("link", "Cut", 300.0, 40.0)]);
    let (world, _) = world(silent()).showing(screen).run("click Cut and press Enter").await;
    assert_eq!(world.desktop.kinds(), [Kind::Click]);
}

/// What was in front before has a "Documents" too.
fn documents(app: &str, title: &str, x: f64) -> ScreenFrame {
    ScreenFrame {
        frontmost_app: app.into(),
        window_title: title.into(),
        ground: Some(Ground { window: app.into(), popups: 0, lists: 0, field: None }),
        ..with_controls(vec![control("push button", "Documents", x, 40.0)])
    }
}

#[tokio::test(start_paused = true)]
async fn a_click_after_opening_something_waits_until_it_is_there() {
    for (said, app) in [("open Dolphin and click Documents", "Dolphin"), ("go to github.com and click Documents", "Firefox")] {
        let world = world(silent()).installed(apps).showing(documents("Firefox", "Old", 100.0)).start();
        let turn = world.submit(said);
        until(|| !world.desktop.kinds().is_empty()).await;
        tokio::time::sleep(ms(600)).await;
        assert_eq!(world.desktop.kinds(), [Kind::OpenApp], "{said}: the old one was not meant");
        world.screen.change(|screen| *screen = documents(app, "New", 700.0));
        assert_eq!(turn.await.unwrap().end, TurnEnd::Succeeded, "{said}");
        assert_eq!(world.desktop.kinds(), [Kind::OpenApp, Kind::Click], "{said}");
        let click = world.desktop.executed.lock().unwrap()[1].0.clone();
        assert!(click.x.is_some_and(|x| x > 700.0), "{said}: the new one is meant");
    }
}

#[tokio::test(start_paused = true)]
async fn a_click_after_opening_something_that_does_not_come_goes_to_the_model() {
    for said in ["switch to Dolphin and click Documents", "go to github.com and click Documents"] {
        let model = Model::script(vec![done(vec![])]);
        let (world, _) = world(model).installed(apps).showing(documents("Firefox", "Old", 100.0)).run(said).await;
        assert_eq!((world.desktop.kinds().len(), world.model.calls()), (1, 1), "{said}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_click_in_an_application_that_is_in_front_already_needs_no_model() {
    let setup = world(silent()).installed(apps).showing(documents("Dolphin", "Home", 100.0));
    let (world, result) = setup.run("switch to Dolphin and click Documents").await;
    assert_eq!((result.end, world.desktop.kinds()), (TurnEnd::Succeeded, vec![Kind::FocusApp, Kind::Click]));
}
