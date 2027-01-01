//! "Undo that" takes back what Skyplane did last, whatever it was.

use crate::support::*;
use cg_core::controls::Control;
use cg_core::engine::{TurnEnd, TurnResult};
use cg_core::key_chord::Modifier;
use cg_core::models::{DesktopAction, DesktopActionKind as Kind, Field, ModelDecision, ScreenFrame};
use cg_core::ports::DecisionChunk;
use std::sync::Arc;
use std::sync::atomic::Ordering;

type Change = fn(&mut ScreenFrame);

/// The search field has `text` in it, or nothing.
fn write(screen: &mut ScreenFrame, text: &str) {
    let summary = screen.ax_summary.split("\n[1]").next().unwrap().to_owned();
    let shown = if text.is_empty() { String::new() } else { format!("\n[1] entry \"Search\" val=\"{text}\"") };
    screen.ax_summary = summary + &shown;
    screen.ground.as_mut().unwrap().field.as_mut().unwrap().text = Some(text.into());
}

/// The search field has the keyboard, and shows what is typed until that is undone.
fn editor(decisions: Vec<ModelDecision>) -> Setup {
    world(Model::script(decisions)).showing(form(field("Search", 100.0, 100.0))).on_action(|action, screen| match action.kind {
        Kind::TypeText => write(screen, action.text.as_deref().unwrap()),
        Kind::PressKey if action.key.as_deref() == Some("z") => write(screen, ""),
        _ => {}
    })
}

/// The answer and the look that ends the turn.
fn finished(action: DesktopAction) -> Vec<ModelDecision> {
    vec![check(vec![action]), done(vec![])]
}

async fn undo(world: &World) -> TurnResult {
    world.engine.submit("undo that").await
}

fn last(world: &World) -> DesktopAction {
    world.desktop.executed.lock().unwrap().last().unwrap().0.clone()
}

fn is_app_undo(action: &DesktopAction) -> bool {
    action.key.as_deref() == Some("z") && action.modifiers == [Modifier::MAIN_NAME]
}

fn note(world: &World) -> String {
    world.model.contexts.lock().unwrap().last().unwrap().memory_context.clone()
}

#[tokio::test(start_paused = true)]
async fn a_typed_text_is_undone_by_the_application_without_the_model() {
    let (world, result) = editor(finished(type_text("Lisbon"))).run("write Lisbon").await;
    assert_eq!(result.end, TurnEnd::Succeeded);
    let asked = world.model.calls();
    assert_eq!(undo(&world).await.end, TurnEnd::Succeeded);
    assert!(is_app_undo(&last(&world)));
    assert_eq!(world.model.calls(), asked, "the field shows that the text is gone");

    let result = undo(&world).await;
    assert_eq!(result.end, TurnEnd::Failed);
    assert!(result.reply.contains("no step of mine"), "{}", result.reply);
    assert_eq!(world.desktop.count(Kind::PressKey), 1, "what is left is the user's");
}

/// The search field held `old` until Skyplane gave it "Lisbon" without the keyboard.
async fn replaced(old: &str, then: Vec<ModelDecision>) -> World {
    let answers = [vec![check(vec![press("a", &[Modifier::MAIN_NAME]), type_text("Lisbon")]), done(vec![])], then].concat();
    let field = field("Search", 100.0, 100.0).map(|field| Field { text: Some(old.into()), can_be_set: true, ..field });
    let setup = world(Model::script(answers)).showing(form(field)).config(|config| config.sets_text = true);
    let (world, result) = setup.run("write Lisbon instead").await;
    assert_eq!(result.end, TurnEnd::Succeeded);
    assert_eq!(*world.desktop.offered.lock().unwrap(), ["Lisbon"]);
    world
}

#[tokio::test(start_paused = true)]
async fn a_text_that_was_replaced_without_the_keyboard_comes_back_without_it() {
    // One would need a yes if it was typed, and one is too long for the model to be told.
    for old in ["Porto", "", "sudo rm -rf /", "two\nlines", &"long ".repeat(5_000)] {
        for said in ["undo that", "deshaz eso"] {
            let world = replaced(old, vec![]).await;
            let asked = world.model.calls();
            assert_eq!(world.engine.submit(said).await.end, TurnEnd::Succeeded, "{said}");
            assert_eq!(*world.desktop.offered.lock().unwrap(), ["Lisbon", old]);
            assert_eq!((world.desktop.kinds().len(), world.model.calls()), (0, asked), "no key, and no look by the model");
            assert!(undo(&world).await.reply.contains("no step of mine"));
        }
    }
}

#[tokio::test(start_paused = true)]
async fn the_old_text_is_left_to_the_model_where_it_may_not_belong() {
    let changes: [(&str, Change); 3] = [
        ("the user typed on", |now| now.ground.as_mut().unwrap().field.as_mut().unwrap().text = Some("Lisbon and Porto".into())),
        ("another window", |now| now.ground.as_mut().unwrap().window = "2".into()),
        ("another field", |now| now.ground.as_mut().unwrap().field.as_mut().unwrap().id = "City".into()),
    ];
    for (name, change) in changes {
        let world = replaced("Porto", vec![done(vec![])]).await;
        world.screen.change(change);
        undo(&world).await;
        assert_eq!((world.desktop.offered.lock().unwrap().len(), world.desktop.kinds().len()), (1, 0), "{name}");
        assert!(note(&world).contains("all of the field was: \"Porto\""), "{name}: {}", note(&world));
    }
    let world = replaced("Porto", vec![say("I cannot.", ModelDecision::default())]).await;
    world.desktop.takes_texts.store(false, Ordering::Relaxed);
    assert_eq!(undo(&world).await.end, TurnEnd::Failed);
    assert_eq!(world.desktop.kinds(), [], "the undo of the application could take back something older");
    assert!(!note(&world).contains("Undoing it has begun"), "nothing happened: {}", note(&world));
    world.desktop.takes_texts.store(true, Ordering::Relaxed);
    let asked = world.model.calls();
    assert_eq!(undo(&world).await.end, TurnEnd::Succeeded);
    assert_eq!((world.desktop.offered.lock().unwrap().last().unwrap().as_str(), world.model.calls()), ("Porto", asked));
}

#[tokio::test(start_paused = true)]
async fn the_model_looks_if_the_text_is_still_there() {
    let cannot = say("This field cannot undo.", ModelDecision::default());
    let answers = [finished(type_text("Lisbon")), vec![cannot]].concat();
    let setup = editor(answers).on_action(|action, screen| {
        if action.kind == Kind::TypeText {
            write(screen, "Lisbon");
        }
    });
    let (world, _) = setup.run("write Lisbon").await;
    let result = undo(&world).await;
    assert_eq!((result.end, result.reply.as_str()), (TurnEnd::Failed, "This field cannot undo."));
    assert!(note(&world).contains("Undoing it has begun"), "{}", note(&world));

    undo(&world).await;
    assert_eq!(world.desktop.count(Kind::PressKey), 1, "a second press could take back something else");
}

#[tokio::test(start_paused = true)]
async fn a_text_that_is_only_partly_undone_goes_to_the_model() {
    let setup = editor([finished(type_text("Lisbon")), finished(press("z", &[Modifier::MAIN_NAME]))].concat());
    let setup = setup.on_action(|action, screen| match action.kind {
        Kind::TypeText => write(screen, "Lisbon"),
        Kind::PressKey if screen.ax_summary.contains("Lisbon") => write(screen, "Lis"),
        _ => write(screen, ""),
    });
    let (world, _) = setup.run("write Lisbon").await;
    assert_eq!(undo(&world).await.end, TurnEnd::Succeeded);
    assert_eq!(world.desktop.count(Kind::PressKey), 2);
}

#[tokio::test(start_paused = true)]
async fn the_same_text_in_another_field_proves_nothing() {
    let other = "\n[0] entry \"City\" val=\"Lisbon\"";
    let mut screen = form(field("Search", 100.0, 100.0));
    screen.ax_summary.push_str(other);
    let (world, _) = editor(finished(type_text("Lisbon"))).showing(screen).run("write Lisbon").await;
    world.screen.change(|now| write(now, "Lisbon and Porto"));
    undo(&world).await;
    assert_eq!(world.desktop.kinds(), [Kind::TypeText]);
}

#[tokio::test(start_paused = true)]
async fn what_the_user_did_since_is_left_to_the_model_to_judge() {
    for is_seen in [true, false] {
        let (world, _) = editor(finished(type_text("Lisbon"))).run("write Lisbon").await;
        if is_seen {
            world.engine.notify_user_input(false).await;
        } else {
            world.engine.lose_sight();
        }
        undo(&world).await;
        assert_eq!(world.desktop.kinds(), [Kind::TypeText]);
        assert!(note(&world).contains("The user may have done something since"), "{}", note(&world));
    }
}

#[tokio::test(start_paused = true)]
async fn a_drawing_that_explains_why_not_undoes_nothing() {
    let ring = cg_core::models::ScreenAnnotation::new(cg_core::models::AnnotationKind::TargetRing);
    let cannot = say("It was sent.", ModelDecision { annotations: vec![ring], ..ModelDecision::default() });
    let answers = [finished(press("return", &[])), vec![cannot]].concat();
    let (world, _) = world(Model::script(answers)).run("send it").await;
    for _ in 0..2 {
        let result = undo(&world).await;
        assert_eq!((result.end, result.reply.as_str()), (TurnEnd::Failed, "It was sent."));
    }
}

#[tokio::test(start_paused = true)]
async fn nothing_is_pressed_where_the_text_is_not() {
    let changes: [(&str, Change); 4] = [
        ("the user typed on", |now| write(now, "Lisbon and Porto")),
        ("another application", |now| now.frontmost_app_id = "org.mozilla.firefox".into()),
        ("another window", |now| now.ground.as_mut().unwrap().window = "2".into()),
        ("another field", |now| now.ground.as_mut().unwrap().field = field("City", 300.0, 100.0)),
    ];
    for (case, change) in changes {
        let (world, _) = editor(finished(type_text("Lisbon"))).run("write Lisbon").await;
        world.screen.change(change);
        undo(&world).await;
        assert_eq!(world.desktop.kinds(), [Kind::TypeText], "{case}");
        let note = note(&world);
        assert!(note.contains("[Undo]") && note.contains("text: Lisbon") && note.contains("KWrite"), "{case}: {note}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_scroll_goes_back_and_the_step_before_it_is_next() {
    let answers = [finished(type_text("Lisbon")), finished(scroll())].concat();
    let (world, _) = editor(answers).run("write Lisbon").await;
    world.engine.submit("show me what is below").await;
    let asked = world.model.calls();

    assert_eq!(undo(&world).await.end, TurnEnd::Succeeded);
    let back = last(&world);
    assert_eq!((back.kind, back.start(), back.delta_y), (Kind::Scroll, scroll().start(), Some(300.0)));

    undo(&world).await;
    assert!(is_app_undo(&last(&world)));
    assert_eq!(world.model.calls(), asked);
}

#[tokio::test(start_paused = true)]
async fn a_switch_is_switched_back_only_while_it_is_as_skyplane_left_it() {
    let bold = |is_on| Control { is_on: Some(is_on), ..control("toggle button", "Bold", 700.0, 100.0) };
    let shown = move |is_on| ScreenFrame { ground: form(None).ground, ..with_controls(vec![bold(is_on)]) };
    let start = || {
        world(Model::script(finished(click(740.0, 112.0)))).showing(shown(false)).on_action(move |action, screen| {
            if action.kind == Kind::Click {
                let is_on = screen.controls.as_ref().unwrap().named[0].is_on.unwrap();
                screen.controls = shown(!is_on).controls;
            }
        })
    };
    let (world, _) = start().run("make it bold").await;
    let asked = world.model.calls();
    assert_eq!(undo(&world).await.end, TurnEnd::Succeeded);
    assert_eq!((world.desktop.count(Kind::Click), world.model.calls()), (2, asked));

    let (world, _) = start().run("make it bold").await;
    world.screen.change(|now| now.controls = shown(false).controls);
    undo(&world).await;
    assert_eq!(world.desktop.count(Kind::Click), 1, "the user has switched it off already");
}

#[tokio::test(start_paused = true)]
async fn what_was_opened_gives_the_front_back() {
    let setup = world(Model::script(vec![done(vec![])])).on_action(|action, screen| {
        if let Some(name) = &action.app_name {
            screen.frontmost_app = name.clone();
            screen.frontmost_app_id = format!("org.{name}");
        }
    });
    let setup = setup.installed(|name| cg_core::ports::Installed::One(name.into()));
    let (world, _) = setup.run("open Firefox").await;
    assert_eq!(undo(&world).await.end, TurnEnd::Succeeded);
    let back = last(&world);
    assert_eq!((back.kind, back.app_name.as_deref()), (Kind::FocusApp, Some("KWrite")));
    assert_eq!(world.model.calls(), 0);
}

#[tokio::test(start_paused = true)]
async fn a_step_without_a_certain_way_back_is_left_to_the_model() {
    let send = DesktopAction { reason: "Search".into(), ..press("return", &[]) };
    let answers = [finished(send), finished(press("left", &["alt"]))].concat();
    let (world, _) = world(Model::script(answers)).run("search").await;
    assert_eq!(undo(&world).await.end, TurnEnd::Succeeded);
    assert!(note(&world).contains("pressKey, reason: Search, keys: return"), "{}", note(&world));
    assert_eq!(world.desktop.count(Kind::PressKey), 2);
    let result = undo(&world).await;
    assert!(result.reply.contains("no step of mine"), "undoing is no step itself: {}", result.reply);
}

#[tokio::test(start_paused = true)]
async fn a_step_that_was_cut_off_is_the_one_to_undo_and_the_work_can_go_on() {
    let model = Model::script(vec![check(vec![type_text("Lisbon")]), check(vec![open_app("Notes")]), done(vec![])]);
    let world = Arc::new(world(model).launch(ms(60_000)).start());
    let turn = world.submit("plan the trip");
    until(|| world.desktop.count(Kind::OpenApp) == 1).await;
    world.engine.interrupt("Stopped").await;
    turn.await.unwrap();

    undo(&world).await;
    let note = note(&world);
    assert!(note.contains("opened: Notes") && note.contains("It was cut off"), "{note}");
    assert_eq!(world.engine.unfinished().as_deref(), Some("plan the trip"));
}

#[tokio::test(start_paused = true)]
async fn a_step_to_undo_among_others_is_left_to_the_model() {
    let (world, _) = world(Model::script(vec![done(vec![])])).showing(form(None)).run("click Go, then undo that").await;
    assert_eq!((world.model.calls(), world.desktop.kinds().len()), (1, 0));
}

#[tokio::test(start_paused = true)]
async fn undo_alone_stays_the_shortcut_of_the_application() {
    let (world, _) = world(Model::script(finished(scroll()))).run("show me what is below").await;
    world.engine.submit("undo").await;
    assert!(is_app_undo(&last(&world)));
}

#[tokio::test(start_paused = true)]
async fn a_step_that_never_happened_is_not_undone() {
    let answers = [finished(type_text("Lisbon")), finished(press("return", &[]))].concat();
    let (world, _) = editor(answers).run("write Lisbon").await;
    // The screen that the key was meant for is gone when it is to be pressed.
    let other = ScreenFrame { window_title: "Other".into(), ..form(field("Search", 100.0, 100.0)) };
    world.screen.fresh.lock().unwrap().push_back(Ok(other));
    world.engine.submit("confirm it").await;
    assert_eq!(world.desktop.count(Kind::PressKey), 0);
    undo(&world).await;
    assert!(is_app_undo(&last(&world)));
}

#[tokio::test(start_paused = true)]
async fn a_text_typed_while_the_model_writes_is_one_step() {
    let text = "Lisbon, then Porto, then the coast down to Faro by train";
    let ends = (5..text.len()).step_by(5);
    let parts = ends.map(|end| (ms(0), DecisionChunk::Text { text: text[..end].into(), index: 0 }));
    let parts = parts.chain([(ms(0), DecisionChunk::Action { action: type_text(text), index: 0 })]).collect();
    let model = Model::script(finished(type_text(text))).writing(parts).delay(ms(50));
    let (world, _) = world(model).showing(form(field("Search", 100.0, 100.0))).run("write the plan").await;
    assert_eq!(world.desktop.typed(), text);
    undo(&world).await;
    assert!(note(&world).contains("text: Lisbon") && !note(&world).contains("only in part"), "{}", note(&world));
    let result = undo(&world).await;
    assert!(result.reply.contains("no step of mine"), "{}", result.reply);
}

#[tokio::test(start_paused = true)]
async fn half_a_text_is_a_step_too() {
    let text = "Lisbon, then Porto, then the coast down to Faro by train";
    let half = DecisionChunk::Text { text: text[..40].into(), index: 0 };
    let model = Model::script(vec![say("I am lost.", ModelDecision::default())]).writing(vec![(ms(0), half)]);
    let (world, result) = world(model).showing(form(field("Search", 100.0, 100.0))).run("write the plan").await;
    assert_eq!(result.end, TurnEnd::Failed);
    let typed = world.desktop.typed();
    assert!(!typed.is_empty() && text.starts_with(&typed), "{typed}");
    undo(&world).await;
    let note = note(&world);
    assert!(note.contains("typeText") && note.contains("text: Lisbon") && note.contains("only in part"), "{note}");
}

#[tokio::test(start_paused = true)]
async fn a_watch_is_no_step_to_undo() {
    let watch = DesktopAction { text: Some("the download has finished".into()), ..DesktopAction::new(Kind::Watch) };
    let (world, _) = editor([finished(type_text("Lisbon")), vec![done(vec![watch])]].concat()).run("write Lisbon").await;
    world.engine.submit("Tell me when this download finishes").await;
    assert_eq!(world.engine.watches().len(), 1);
    assert_eq!(undo(&world).await.end, TurnEnd::Succeeded);
    assert!(is_app_undo(&last(&world)), "the text is the last thing that Skyplane did");
}
