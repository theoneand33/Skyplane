//! Several actions in one answer: which may follow each other, and what stops them.

use crate::support::*;
use cg_core::controls::{Control, Controls, Focused, Page};
use cg_core::engine::TurnEnd;
use cg_core::key_chord::Modifier;
use cg_core::models::{DesktopAction, DesktopActionKind as Kind, Field, Ground, ModelDecision, Rect2D, ScreenFrame};
use cg_core::ports::{DecisionChunk, Selection};
use std::sync::atomic::{AtomicUsize, Ordering};

fn search() -> Option<Field> {
    field("Search", 100.0, 100.0)
}

fn city() -> Option<Field> {
    field("City", 300.0, 100.0)
}

fn set_focus(screen: &mut ScreenFrame, focused: Option<Field>) {
    screen.ground.as_mut().unwrap().field = focused;
}

/// Clicks give the keyboard to the field under them, as an application does.
fn click_focuses(action: &DesktopAction, screen: &mut ScreenFrame) {
    match action.start().filter(|_| action.kind == Kind::Click) {
        Some(at) if at.x < 200.0 => set_focus(screen, search()),
        Some(at) if at.x < 400.0 => set_focus(screen, city()),
        _ => {}
    }
}

fn click_search() -> DesktopAction {
    click(140.0, 112.0)
}

fn enter() -> DesktopAction {
    press("Return", &[])
}

/// Runs the answer. Afterwards the model only looks.
async fn run(actions: Vec<DesktopAction>, effect: fn(&DesktopAction, &mut ScreenFrame)) -> (World, Vec<String>) {
    let model = Model::script(vec![check(actions), say("Seen.", done(vec![]))]);
    let (world, result) = world(model).showing(form(None)).on_action(effect).run("Do it").await;
    assert_eq!((result.end, result.steps), (TurnEnd::Succeeded, 2));
    let deferred = result.outcomes.iter().filter(|outcome| outcome.skipped_due_to_stale_frame);
    let deferred = deferred.map(|outcome| outcome.detail.clone()).collect();
    (world, deferred)
}

#[tokio::test(start_paused = true)]
async fn a_search_and_a_form_need_one_answer() {
    let searching = vec![click_search(), type_text("report"), enter()];
    let replacing = vec![click_search(), press("a", &[Modifier::MAIN_NAME]), type_text("report"), press("tab", &[])];
    let filling = vec![click_search(), type_text("report"), click(340.0, 112.0), type_text("London"), click(540.0, 112.0)];
    let select = || press("a", &[Modifier::MAIN_NAME]);
    let replacing_two = vec![click_search(), select(), type_text("report"), click(340.0, 112.0), select(), type_text("London")];
    for actions in [searching, replacing, filling, replacing_two] {
        let kinds: Vec<_> = actions.iter().map(|action| action.kind).collect();
        let (world, deferred) = run(actions, click_focuses).await;
        assert_eq!((world.desktop.kinds(), deferred.len()), (kinds, 0));
    }
}

#[tokio::test(start_paused = true)]
async fn a_text_goes_on_in_the_field_that_the_model_saw_with_the_keyboard() {
    for (now, runs) in [(search(), 2), (city(), 1), (None, 1)] {
        let model = Model::script(vec![check(vec![type_text("report"), enter()]), done(vec![])]);
        let moved = now.clone();
        let (world, _) =
            world(model).showing(form(search())).on_action(move |_, screen| set_focus(screen, moved.clone())).run("Search").await;
        assert_eq!(world.desktop.kinds().len(), runs, "{now:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn whatever_cannot_be_shown_to_hold_leads_to_a_new_look() {
    type Change = fn(&DesktopAction, &mut ScreenFrame);
    let cases: [(&str, Change); 9] = [
        ("a dialog or a menu opened", |action, screen| {
            click_focuses(action, screen);
            screen.ground.as_mut().unwrap().popups = 1;
        }),
        ("another window came to the front", |action, screen| {
            click_focuses(action, screen);
            screen.ground.as_mut().unwrap().window = "2".into();
        }),
        ("another window came to the front", |action, screen| {
            click_focuses(action, screen);
            screen.frontmost_app_id = "org.kde.kate".into();
        }),
        ("the display changed", |action, screen| {
            click_focuses(action, screen);
            screen.image_width = 1_000;
        }),
        ("the front window is not known", |_, screen| screen.ground = None),
        ("no text field is known to have the keyboard", |_, _| {}),
        ("another field has the keyboard", |_, screen| set_focus(screen, city())),
        // Something else than what the model saw has opened, such as a page.
        ("the front window is not known", |_, screen| {
            screen.ground = None;
            screen.perceptual_hash = !0;
        }),
        ("no text field is known to have the keyboard", |action, screen| {
            click_focuses(action, screen);
            screen.ground = Some(Ground { field: None, ..screen.ground.clone().unwrap() });
        }),
    ];
    for (reason, effect) in cases {
        let (world, deferred) = run(vec![click_search(), type_text("secret"), enter()], effect).await;
        assert_eq!(world.desktop.kinds(), [Kind::Click], "{reason}");
        assert_eq!(deferred.len(), 2, "{reason}");
        assert!(deferred[0].ends_with(reason), "{reason}: {}", deferred[0]);
    }
}

#[tokio::test(start_paused = true)]
async fn a_password_field_or_dialog_that_blocks_the_look_blocks_the_input() {
    let model = Model::script(vec![check(vec![click_search(), type_text("secret"), enter()])]);
    let world = world(model).showing(form(None)).on_action(click_focuses).start();
    let blocked = || Err(cg_core::ports::CaptureError("Screen capture blocked: a password field has the keyboard.".into()));
    // Before the click everything is right. Then one look comes between the actions, and one after them.
    world.screen.fresh.lock().unwrap().extend([Ok(form(None)), blocked(), blocked()]);
    let result = world.engine.submit("Sign in").await;
    assert_eq!((result.end, result.reply.as_str()), (TurnEnd::Failed, "Could not verify the result."));
    assert_eq!(world.desktop.kinds(), [Kind::Click]);
}

#[tokio::test(start_paused = true)]
async fn only_what_rests_on_the_same_field_follows() {
    let go = || click(540.0, 112.0);
    let double = DesktopAction { kind: Kind::DoubleClick, ..click_search() };
    for (first, second) in [
        (go(), go()),
        (go(), DesktopAction { kind: Kind::DoubleClick, ..click_search() }),
        (go(), DesktopAction { kind: Kind::RightClick, ..click_search() }),
        (DesktopAction { kind: Kind::RightClick, ..go() }, click_search()),
        (go(), enter()),
        (click_search(), enter()),
        (click_search(), press("delete", &[])),
        (double, type_text("a")),
        (enter(), type_text("a")),
        (press("l", &[Modifier::MAIN_NAME]), type_text("a")),
        (press("tab", &[]), type_text("a")),
        (type_text("a"), type_text("b")),
        (type_text("a\n"), enter()),
        (type_text("a\t"), enter()),
        (type_text("a\n"), go()),
        (type_text("a"), press("w", &[Modifier::MAIN_NAME])),
        (type_text("a"), press("return", &[Modifier::MAIN_NAME])),
        (type_text("a"), press("escape", &[])),
    ] {
        let what = format!("{:?} {:?} then {:?} {:?}", first.key, first.text, second.key, second.text);
        let model = Model::script(vec![check(vec![first, second]), done(vec![])]);
        let (world, _) = world(model).showing(form(search())).on_action(click_focuses).run("Do both").await;
        assert_eq!(world.desktop.kinds().len(), 1, "{what}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_click_after_a_text_needs_its_target_in_the_same_place() {
    type Change = fn(&mut ScreenFrame);
    let cases: [(&str, Change); 5] = [
        ("moved", |screen| screen.controls = with_controls(vec![control("push button", "Go", 500.0, 105.0)]).controls),
        ("another label", |screen| screen.controls = with_controls(vec![control("push button", "Buy", 500.0, 100.0)]).controls),
        ("gone", |screen| screen.controls = with_controls(vec![control("entry", "Search", 100.0, 100.0)]).controls),
        ("unknown", |screen| screen.controls = None),
        ("another picture", |screen| screen.perceptual_hash = !0),
    ];
    for (case, change) in cases {
        let model = Model::script(vec![check(vec![type_text("report"), click(540.0, 112.0)]), done(vec![])]);
        let (world, _) = world(model).showing(form(search())).on_action(move |_, screen| change(screen)).run("Search").await;
        assert_eq!(world.desktop.kinds(), [Kind::TypeText], "{case}");
    }
}

/// Five checkboxes below each other, a counter and a button.
fn checkboxes() -> ScreenFrame {
    let mut named: Vec<_> =
        (0..5).map(|row| control("check box", &format!("Day {row}"), 100.0, 100.0 + 40.0 * f64::from(row))).collect();
    named.push(control("label", "0 selected", 300.0, 100.0));
    named.push(control("push button", "Apply", 500.0, 100.0));
    ScreenFrame { controls: with_controls(named).controls, ..form(None) }
}

fn tick(row: u8) -> DesktopAction {
    click(140.0, 112.0 + 40.0 * f64::from(row))
}

fn change_controls(screen: &mut ScreenFrame, change: impl FnOnce(&mut Vec<Control>)) {
    let mut controls = Controls::clone(screen.controls.as_ref().unwrap());
    change(&mut controls.named);
    screen.controls = Some(controls.into());
}

#[tokio::test(start_paused = true)]
async fn five_checkboxes_need_one_answer() {
    let count = |_: &DesktopAction, screen: &mut ScreenFrame| {
        change_controls(screen, |named| {
            // The text of the counter and its width change, and so does what the button says.
            named[5].label += "!";
            named[5].place.as_mut().unwrap().width += 5.0;
            named[6].label += "!";
        });
    };
    let ticks: Vec<_> = (0..5).map(tick).collect();
    // A web page is often too large to be read as a whole.
    for (streams, unread) in [(false, 0), (true, 0), (false, 90)] {
        let model = Model::script(vec![check(ticks.clone()), done(vec![])]);
        let model = if streams { model.streaming() } else { model };
        let screen = partly_read(checkboxes(), unread);
        let (world, result) = world(model).showing(screen).on_action(count).run("Tick all").await;
        assert_eq!((result.end, result.steps), (TurnEnd::Succeeded, 2));
        assert_eq!(world.desktop.kinds(), [Kind::Click; 5], "streams: {streams}, unread: {unread}");
    }
}

#[tokio::test(start_paused = true)]
async fn places_that_were_only_rounded_differently_have_not_moved() {
    for (by, runs) in [(0.8, 2), (4.0, 1)] {
        let model = Model::script(vec![check(vec![tick(0), tick(1)]), done(vec![])]);
        let shift = move |_: &DesktopAction, screen: &mut ScreenFrame| {
            change_controls(screen, |named| named.iter_mut().for_each(|control| control.place.as_mut().unwrap().y += by));
        };
        let (world, _) = world(model).showing(checkboxes()).on_action(shift).run("Tick both").await;
        assert_eq!(world.desktop.kinds().len(), runs, "by {by}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_click_that_opens_closes_or_moves_something_ends_the_answer() {
    type Change = fn(&mut ScreenFrame);
    let cases: [(&str, Change); 13] = [
        ("something opened in a part that was not read", |screen| *screen = partly_read(screen.clone(), 1)),
        ("a menu opened", |screen| screen.ground.as_mut().unwrap().popups = 2),
        ("a dialog closed", |screen| screen.ground.as_mut().unwrap().popups = 0),
        ("a list opened", |screen| screen.ground.as_mut().unwrap().lists = 1),
        ("another window", |screen| screen.ground.as_mut().unwrap().window = "2".into()),
        ("another page", |screen| screen.window_title = "Next".into()),
        ("another picture", |screen| screen.perceptual_hash = !0),
        ("unknown controls", |screen| screen.controls = None),
        ("a button appeared", |screen| change_controls(screen, |named| named.push(control("push button", "Undo", 700.0, 100.0)))),
        ("a button went away", |screen| change_controls(screen, |named| named.truncate(6))),
        ("another control moved", |screen| change_controls(screen, |named| named[6].place.as_mut().unwrap().y += 40.0)),
        ("the target has another name", |screen| change_controls(screen, |named| named[1].label = "Delete".into())),
        ("the target is switched off", |screen| change_controls(screen, |named| named[1].is_reachable = false)),
    ];
    for (case, change) in cases {
        let mut before = checkboxes();
        before.ground.as_mut().unwrap().popups = 1;
        let model = Model::script(vec![check(vec![tick(0), tick(1)]), done(vec![])]);
        let (world, _) = world(model).showing(before).on_action(move |_, screen| change(screen)).run("Tick both").await;
        assert_eq!(world.desktop.kinds(), [Kind::Click], "{case}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_click_on_the_text_of_a_control_is_a_click_on_the_control() {
    let cases = [
        ("check box", "static", "Day 0", 2),
        ("check box", "static", "Help", 1),
        ("check box", "slider", "Day 0", 1),
        ("link", "static", "Day 0", 1),
    ];
    for (role, inside, text, runs) in cases {
        let mut screen = checkboxes();
        change_controls(&mut screen, |named| {
            named[0].role = role.into();
            let place = Some(Rect2D::new(120.0, 104.0, 40.0, 16.0));
            named.push(Control { place, ..control(inside, text, 0.0, 0.0) });
        });
        let model = Model::script(vec![check(vec![tick(0), tick(1)]), done(vec![])]);
        let (world, _) = world(model).showing(screen).run("Click both").await;
        assert_eq!(world.desktop.kinds().len(), runs, "{inside} {text} in a {role}");
    }
}

#[tokio::test(start_paused = true)]
async fn nothing_follows_a_click_on_what_may_open_something_later() {
    let roles = [("push button", 2), ("radio button", 2), ("toggle button", 2), ("entry", 2)];
    let openers = ["combo box", "link", "list item", "menu", "menu item", "page tab", "push button menu", "label"];
    for (role, runs) in roles.into_iter().chain(openers.map(|role| (role, 1))) {
        let mut screen = checkboxes();
        change_controls(&mut screen, |named| named[0].role = role.into());
        let model = Model::script(vec![check(vec![tick(0), tick(1)]), done(vec![])]);
        let (world, _) = world(model).showing(screen).run("Click both").await;
        assert_eq!(world.desktop.kinds().len(), runs, "{role}");
    }
}

#[tokio::test(start_paused = true)]
async fn each_action_is_judged_on_its_own() {
    // In a chat, Enter sends. The user only asked for a draft.
    let model = Model::script(vec![check(vec![type_text("On my way"), enter()])]);
    let chat = ScreenFrame { frontmost_app: "Slack".into(), frontmost_app_id: "com.slack.Slack".into(), ..form(search()) };
    let world = world(model).showing(chat).start();
    let turn = world.submit("Draft a message to Anna");
    let pending = world.confirmation().await;
    assert_eq!((asked_action(&pending).kind, world.desktop.kinds()), (Kind::PressKey, vec![Kind::TypeText]));
    world.engine.respond_to_confirmation(&pending.id, false);
    assert_eq!(turn.await.unwrap().reply, "Action denied.");
    assert_eq!(world.desktop.kinds(), [Kind::TypeText]);
}

#[tokio::test(start_paused = true)]
async fn an_answer_to_a_joined_action_counts_only_for_the_same_field() {
    for moves in [false, true] {
        let model = Model::script(vec![check(vec![type_text("On my way"), enter()]), done(vec![])]);
        let chat = ScreenFrame { frontmost_app: "Slack".into(), frontmost_app_id: "com.slack.Slack".into(), ..form(search()) };
        let world = world(model).showing(chat).start();
        let turn = world.submit("Draft a message to Anna");
        let pending = world.confirmation().await;
        if moves {
            world.screen.change(|now| set_focus(now, city()));
        }
        world.engine.respond_to_confirmation(&pending.id, true);
        assert_eq!(turn.await.unwrap().end, TurnEnd::Succeeded);
        assert_eq!(world.desktop.count(Kind::PressKey), usize::from(!moves));
    }
}

#[tokio::test(start_paused = true)]
async fn a_click_that_pays_waits_for_the_user_also_after_a_text() {
    let pay = DesktopAction { reason: "Pay now".into(), ..click(540.0, 112.0) };
    let world = world(Model::script(vec![check(vec![type_text("London"), pay])])).showing(form(city())).start();
    let turn = world.submit("Fill in London");
    let pending = world.confirmation().await;
    assert_eq!((asked_action(&pending).kind, world.desktop.kinds()), (Kind::Click, vec![Kind::TypeText]));
    world.engine.respond_to_confirmation(&pending.id, false);
    turn.await.unwrap();
    assert_eq!(world.desktop.kinds(), [Kind::TypeText]);
}

#[tokio::test(start_paused = true)]
async fn stopping_between_two_actions_stops_the_second() {
    // Nothing shows that the click arrived.
    let model = Model::script(vec![check(vec![click_search(), type_text("report")])]);
    let world = world(model).showing(form(None)).config(|c| c.settle = ms(500)).start();
    let turn = world.submit("Search");
    until(|| world.desktop.kinds() == [Kind::Click]).await;
    world.engine.interrupt("Stop").await;
    assert_eq!(turn.await.unwrap().end, TurnEnd::Cancelled);
    tokio::time::sleep(ms(20)).await;
    assert_eq!(world.desktop.kinds(), [Kind::Click]);
}

#[tokio::test(start_paused = true)]
async fn the_next_action_waits_unless_the_screen_shows_that_the_last_one_worked() {
    let cases = [
        ("the field has the keyboard", vec![click_search(), type_text("report")], 0),
        ("suggestions may come", vec![click_search(), type_text("report"), enter()], 1),
        ("they may cover the button", vec![click_search(), type_text("report"), click(540.0, 112.0)], 1),
        ("the button may open something", vec![click(540.0, 112.0), click(340.0, 112.0)], 1),
    ];
    for (why, actions, waits) in cases {
        let (started, count) = (tokio::time::Instant::now(), actions.len());
        let model = Model::script(vec![done(actions)]);
        let settle = |config: &mut cg_core::engine::EngineConfig| config.settle = ms(400);
        let (world, _) = world(model).showing(form(None)).on_action(click_focuses).config(settle).run("Do it").await;
        assert_eq!(world.desktop.kinds().len(), count, "{why}");
        let took = started.elapsed();
        assert!(took >= ms(400) * waits && took < ms(400) * (waits + 1), "{why}: {took:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn the_pointer_sets_off_for_the_next_click_while_the_application_answers() {
    let started = tokio::time::Instant::now();
    let model = Model::script(vec![done(vec![click(540.0, 112.0), click(340.0, 112.0)])]);
    let world = world(model).showing(form(None)).glide(Some(ms(300))).config(|c| c.settle = ms(300));
    let (world, _) = world.run("Do it").await;
    assert_eq!(world.desktop.log().iter().filter(|entry| *entry == "execute:click").count(), 2);
    assert!(started.elapsed() < ms(300) * 3, "{:?}", started.elapsed());
}

#[tokio::test(start_paused = true)]
async fn a_broken_action_ends_the_answer_and_is_told_to_the_model() {
    let looks = AtomicUsize::new(0);
    let model = Model::answering(move |_| {
        let first = looks.fetch_add(1, Ordering::SeqCst) == 0;
        Ok(if first { ModelDecision { is_cut: true, ..check(vec![type_text("report")]) } } else { done(vec![]) })
    });
    let (world, result) = world(model).showing(form(search())).run("Search").await;
    assert_eq!((result.end, result.steps, world.desktop.kinds().len()), (TurnEnd::Succeeded, 2, 1));
    let contexts = world.model.contexts.lock().unwrap();
    let told = contexts[1].previous_outcomes.last().unwrap();
    assert!(!told.succeeded && told.detail.contains("could not be understood"), "{told:?}");
}

#[tokio::test(start_paused = true)]
async fn enter_does_not_take_a_suggestion_that_the_model_has_not_seen() {
    type Change = fn(&mut ScreenFrame);
    let cases: [(Change, usize); 6] = [
        (|_| {}, 2),
        (|screen| *screen = partly_read(screen.clone(), 1), 1),
        (|screen| screen.controls = None, 1),
        (|screen| screen.perceptual_hash = 1, 2),
        (|screen| screen.ground.as_mut().unwrap().lists = 1, 1),
        (|screen| screen.perceptual_hash = !0, 1),
    ];
    for (suggest, runs) in cases {
        for key in ["return", "tab"] {
            let model = Model::script(vec![check(vec![type_text("report"), press(key, &[])]), done(vec![])]);
            let (world, _) = world(model).showing(form(search())).on_action(move |_, screen| suggest(screen)).run("Search").await;
            assert_eq!(world.desktop.kinds().len(), runs, "{key}");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn in_a_partly_read_window_enter_needs_a_field_that_was_read() {
    let unread = field("Unread", 700.0, 100.0);
    for (focused, unread, runs) in [(search(), 90, 2), (unread.clone(), 90, 1), (unread, 0, 2)] {
        let model = Model::script(vec![check(vec![type_text("report"), enter()]), done(vec![])]);
        let screen = partly_read(form(focused.clone()), unread);
        let (world, _) = world(model).showing(screen).run("Search").await;
        assert_eq!(world.desktop.kinds().len(), runs, "{focused:?}, unread: {unread}");
    }
}

/// Five checkboxes, a link and a field on a page whose place in the window is not known, as in Ardia. Only the
/// button "Back" belongs to the window itself.
fn page() -> ScreenFrame {
    let mut named: Vec<_> =
        (0..5).map(|row| control("check box", &format!("Day {row}"), 10.0, 10.0 + 40.0 * f64::from(row))).collect();
    named.push(control("link", "Help", 10.0, 210.0));
    named.push(control("entry", "Name", 10.0, 250.0));
    let bounds = display().bounds;
    let mut screen =
        ScreenFrame { controls: with_controls(vec![control("push button", "Back", 0.0, 0.0)]).controls, ..form(None) };
    change_page(&mut screen, |page| {
        *page = Some(Page { width: bounds.width - 100.0, height: bounds.height - 100.0, named, focused: None })
    });
    screen
}

fn change_page(screen: &mut ScreenFrame, change: impl FnOnce(&mut Option<Page>)) {
    let mut controls = Controls::clone(screen.controls.as_ref().unwrap());
    change(&mut controls.page);
    screen.controls = Some(controls.into());
}

/// The keyboard on something in this row of the page.
fn focus(id: &str, role: &str, row: usize) -> Option<Focused> {
    let place = control(role, id, 10.0, 10.0 + 40.0 * row as f64).place;
    Some(Focused { id: id.into(), role: role.into(), is_on: None, place })
}

/// The page begins at (90, 90) in the window. A click gives the keyboard to what is there.
fn click_on_page(action: &DesktopAction, screen: &mut ScreenFrame) {
    let Some(at) = action.start().filter(|_| action.kind == Kind::Click) else { return };
    let given = match ((at.y - 100.0) / 40.0) as usize {
        row @ 0..5 => focus(&format!("Day {row}"), "check box", row),
        5 => focus("Help", "link", 5),
        6 => focus("Name", "entry", 6),
        row => focus("Page", "document web", row),
    };
    let writes = given.as_ref().is_some_and(|given| given.role == "entry");
    set_focus(
        screen,
        writes.then(|| Field { id: "Name".into(), place: None, text: None, is_selected: false, can_be_set: false }),
    );
    change_page(screen, |page| page.as_mut().unwrap().focused = given);
}

#[tokio::test(start_paused = true)]
async fn checkboxes_on_a_page_at_an_unknown_place_need_one_answer() {
    let ticks: Vec<_> = (0..5).map(tick).collect();
    for streams in [false, true] {
        let model = Model::script(vec![check(ticks.clone()), done(vec![])]);
        let model = if streams { model.streaming() } else { model };
        let (world, result) = world(model).showing(page()).on_action(click_on_page).run("Tick all").await;
        assert_eq!((result.end, result.steps), (TurnEnd::Succeeded, 2));
        assert_eq!(world.desktop.kinds(), [Kind::Click; 5], "streams: {streams}");
    }
}

#[tokio::test(start_paused = true)]
async fn on_a_page_at_an_unknown_place_nothing_follows_what_is_not_certain() {
    type Change = fn(&DesktopAction, &mut ScreenFrame);
    let cases: [(&str, u8, Change); 9] = [
        ("a link", 5, click_on_page),
        ("nothing that takes clicks", 9, click_on_page),
        ("the keyboard stayed where it was", 0, |_, _| {}),
        ("a control appeared", 0, |action, screen| {
            click_on_page(action, screen);
            change_page(screen, |page| page.as_mut().unwrap().named.push(control("push button", "Undo", 200.0, 10.0)));
        }),
        ("a control moved", 0, |action, screen| {
            click_on_page(action, screen);
            change_page(screen, |page| page.as_mut().unwrap().named[1].place.as_mut().unwrap().y += 40.0);
        }),
        ("a control has another name", 0, |action, screen| {
            click_on_page(action, screen);
            change_page(screen, |page| page.as_mut().unwrap().named[1].label = "Delete".into());
        }),
        ("something far from the click got the keyboard", 0, |action, screen| {
            click_on_page(action, screen);
            change_page(screen, |page| page.as_mut().unwrap().focused = focus("Day 4", "check box", 4));
        }),
        ("it is not known where that is", 0, |action, screen| {
            click_on_page(action, screen);
            change_page(screen, |page| page.as_mut().unwrap().focused.as_mut().unwrap().place = None);
        }),
        ("the page is gone", 0, |action, screen| {
            click_on_page(action, screen);
            change_page(screen, |page| *page = None);
        }),
    ];
    for (case, row, effect) in cases {
        let model = Model::script(vec![check(vec![tick(row), tick(1)]), done(vec![])]);
        let (world, _) = world(model).showing(page()).on_action(effect).run("Tick both").await;
        assert_eq!(world.desktop.kinds(), [Kind::Click], "{case}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_checkbox_that_had_the_keyboard_is_known_by_its_tick() {
    for (is_ticked, runs) in [(true, 2), (false, 1)] {
        let mut screen = page();
        click_on_page(&tick(0), &mut screen);
        let model = Model::script(vec![check(vec![tick(0), tick(1)]), done(vec![])]);
        let effect = move |action: &DesktopAction, screen: &mut ScreenFrame| {
            click_on_page(action, screen);
            if is_ticked {
                change_page(screen, |page| page.as_mut().unwrap().focused.as_mut().unwrap().is_on = Some(true));
            }
        };
        let (world, _) = world(model).showing(screen).on_action(effect).run("Tick both").await;
        assert_eq!(world.desktop.kinds().len(), runs, "ticked: {is_ticked}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_text_goes_into_a_field_of_the_page_only_if_the_click_gave_it_the_keyboard() {
    for (had_it, runs) in [(false, 3), (true, 1)] {
        let mut screen = page();
        if had_it {
            click_on_page(&tick(6), &mut screen);
        }
        let model = Model::script(vec![check(vec![tick(6), type_text("Anna"), enter()]), done(vec![])]);
        let (world, result) = world(model).showing(screen).on_action(click_on_page).run("Enter the name").await;
        assert_eq!(world.desktop.kinds().len(), runs, "had it: {had_it}");
        let is_unclear = result.outcomes.iter().any(|outcome| outcome.detail.ends_with("whether the click reached the field"));
        assert_eq!(is_unclear, had_it);
    }
}

#[tokio::test(start_paused = true)]
async fn a_text_does_not_go_into_a_field_that_a_click_elsewhere_gave_the_keyboard() {
    let model = Model::script(vec![check(vec![tick(0), type_text("Anna")]), done(vec![])]);
    let effect = |_: &DesktopAction, screen: &mut ScreenFrame| click_on_page(&tick(6), screen);
    let (world, _) = world(model).showing(page()).on_action(effect).run("Enter the name").await;
    assert_eq!(world.desktop.kinds(), [Kind::Click]);
}

#[tokio::test(start_paused = true)]
async fn on_a_partly_read_page_at_an_unknown_place_no_click_follows() {
    let model = Model::script(vec![check(vec![tick(0), tick(1)]), done(vec![])]);
    let (world, _) = world(model).showing(partly_read(page(), 3)).on_action(click_on_page).run("Tick both").await;
    assert_eq!(world.desktop.kinds(), [Kind::Click]);
}

// What the model only expects

fn named(label: &str) -> DesktopAction {
    DesktopAction { named: Some(label.into()), reason: "Choose it".into(), ..DesktopAction::new(Kind::Click) }
}

/// The form with a dialog that has a field, a button and one that is called like a button behind it.
fn with_dialog(screen: &mut ScreenFrame) {
    let mut named = screen.controls.as_ref().unwrap().named.clone();
    named.extend([
        control("entry", "File name", 100.0, 300.0),
        control("push button", "Save now", 300.0, 300.0),
        control("push button", "Go", 500.0, 300.0),
    ]);
    let ground = Ground { popups: 1, ..screen.ground.clone().unwrap() };
    *screen = ScreenFrame { ground: Some(ground), ..with_controls(named) };
}

fn is_at(action: &DesktopAction, x: f64, y: f64) -> bool {
    action.start().is_some_and(|at| (at.x - x).abs() < 40.0 && (at.y - y).abs() < 12.0)
}

/// "Go" opens the dialog, which gives its field the keyboard, and each of its buttons closes it.
fn dialog(action: &DesktopAction, screen: &mut ScreenFrame) {
    if is_at(action, 540.0, 112.0) {
        with_dialog(screen);
        set_focus(screen, field("File name", 100.0, 300.0));
    } else if is_at(action, 340.0, 312.0) || is_at(action, 540.0, 312.0) {
        *screen = form(None);
    } else if let Some(text) = &action.text {
        let field = screen.ground.as_mut().unwrap().field.as_mut().unwrap();
        field.text.as_mut().unwrap().push_str(text);
    }
}

#[tokio::test(start_paused = true)]
async fn what_opens_is_used_by_its_name_in_the_same_answer() {
    let go = || click(540.0, 112.0);
    let filling = vec![go(), named("File name"), type_text("notes"), named("Save now")];
    let short = vec![go(), named("Name"), type_text("notes"), named("Save now")];
    for (actions, clicks) in [(filling, 2), (short, 2), (vec![go(), named("save now")], 2), (vec![go(), named("Go")], 2)] {
        for streams in [false, true] {
            let model = Model::script(vec![ModelDecision { needs_verification: true, ..done(actions.clone()) }]);
            let model = if streams { model.streaming() } else { model };
            let (world, result) = world(model).showing(form(None)).on_action(dialog).run("Save it").await;
            assert_eq!((result.end, result.steps), (TurnEnd::Succeeded, 1), "the dialog has closed: {:?}", result.outcomes);
            assert_eq!(world.desktop.count(Kind::Click), clicks, "a field that has the keyboard needs no click");
            assert_eq!(result.outcomes.len(), actions.len());
        }
    }
}

#[tokio::test(start_paused = true)]
async fn an_error_right_after_the_dialog_closed_is_for_the_model() {
    let actions = vec![click(540.0, 112.0), named("Save now")];
    let model = Model::script(vec![ModelDecision { needs_verification: true, ..done(actions) }, done(vec![])]);
    let setup = world(model).showing(form(None)).on_action(dialog).config(|config| config.settle = ms(300));
    let world = setup.start();
    let turn = world.submit("Save it");
    until(|| world.desktop.count(Kind::Click) == 2).await;
    tokio::time::sleep(ms(100)).await;
    world.screen.change(|screen| screen.ground.as_mut().unwrap().popups += 1);
    turn.await.unwrap();
    assert_eq!(world.model.calls(), 2);
}

#[tokio::test(start_paused = true)]
async fn what_opens_late_is_waited_for() {
    let model =
        Model::script(vec![ModelDecision { needs_verification: true, ..done(vec![click(540.0, 112.0), named("Save now")]) }]);
    let world = world(model).showing(form(None)).start();
    let later = async {
        while world.desktop.kinds().is_empty() {
            tokio::time::sleep(ms(5)).await;
        }
        tokio::time::sleep(ms(700)).await;
        world.screen.change(with_dialog);
    };
    let (result, ()) = tokio::join!(world.engine.submit("Save it"), later);
    assert_eq!(world.desktop.count(Kind::Click), 2, "{:?}", result.outcomes);
}

#[tokio::test(start_paused = true)]
async fn what_does_not_come_or_is_not_the_only_one_goes_back_to_the_model() {
    let twice = |action: &DesktopAction, screen: &mut ScreenFrame| {
        if is_at(action, 540.0, 112.0) {
            with_dialog(screen);
            let controls = screen.controls.as_ref().unwrap();
            let mut named = controls.named.clone();
            named.push(control("push button", "Save now", 700.0, 300.0));
            screen.controls = Some(Controls { named, ..Controls::clone(controls) }.into());
        }
    };
    type Change = Box<dyn Fn(&DesktopAction, &mut ScreenFrame) + Send + Sync>;
    let cases: [(&str, Change); 4] = [
        ("Print", Box::new(dialog)),
        // Only a field may be called more than that.
        ("Save", Box::new(dialog)),
        ("Save now", Box::new(twice)),
        ("City", Box::new(dialog)),
    ];
    for (name, effect) in cases {
        let model = Model::script(vec![check(vec![click(540.0, 112.0), named(name)]), say("Seen.", done(vec![]))]);
        let (world, result) = world(model).showing(form(None)).on_action(effect).run("Do it").await;
        assert_eq!((world.desktop.count(Kind::Click), result.steps), (1, 2), "{name}");
        assert!(result.outcomes[1].skipped_due_to_stale_frame, "{name}");
    }
}

#[tokio::test(start_paused = true)]
async fn the_label_of_what_opens_decides_whether_the_user_is_asked() {
    let deletes = |action: &DesktopAction, screen: &mut ScreenFrame| {
        if is_at(action, 540.0, 112.0) {
            *screen = with_controls(vec![control("push button", "Delete", 100.0, 300.0)]);
            screen.ground = Some(Ground { window: "1".into(), popups: 1, lists: 0, field: None });
        }
    };
    let model = Model::script(vec![check(vec![click(540.0, 112.0), named("Delete")])]);
    let world = world(model).showing(form(None)).on_action(deletes).start();
    let turn = world.submit("Tidy up");
    let pending = world.confirmation().await;
    let action = asked_action(&pending);
    assert!(action.reason.contains("Delete"), "{}", action.reason);
    world.engine.respond_to_confirmation(&pending.id, false);
    assert_eq!(turn.await.unwrap().end, TurnEnd::Failed);
    assert_eq!(world.desktop.count(Kind::Click), 1);
}

#[tokio::test(start_paused = true)]
async fn a_shortcut_that_gives_a_field_the_keyboard_can_be_followed_by_a_text() {
    let address = |action: &DesktopAction, screen: &mut ScreenFrame| {
        if action.kind == Kind::PressKey {
            set_focus(screen, city());
        }
    };
    let actions = vec![press("l", &[Modifier::MAIN_NAME]), type_text("example.org"), enter()];
    let model = Model::script(vec![check(actions), done(vec![])]);
    let (world, _) = world(model).showing(form(search())).on_action(address).run("Go there").await;
    assert_eq!(world.desktop.kinds(), [Kind::PressKey, Kind::TypeText, Kind::PressKey]);
}

/// Does the first action, and lets the application answer only later.
async fn answered_late(before: ScreenFrame, actions: Vec<DesktopAction>, answers: [fn(&mut ScreenFrame); 3]) -> Vec<Kind> {
    let [at_once, later, then] = answers;
    let model = Model::script(vec![check(actions), done(vec![])]);
    let count = AtomicUsize::new(0);
    let answer = move |_: &DesktopAction, screen: &mut ScreenFrame| {
        if count.fetch_add(1, Ordering::SeqCst) == 0 {
            at_once(screen);
        }
    };
    let world = world(model).showing(before).on_action(answer).config(|config| config.settle = ms(100)).start();
    let turn = world.submit("Do it");
    until(|| world.desktop.kinds().len() == 1).await;
    tokio::time::sleep(ms(300)).await;
    assert_eq!(world.desktop.kinds().len(), 1, "nothing runs before the application has answered");
    world.screen.change(later);
    tokio::time::sleep(ms(40)).await;
    world.screen.change(then);
    assert_eq!(turn.await.unwrap().end, TurnEnd::Succeeded);
    world.desktop.kinds()
}

#[tokio::test(start_paused = true)]
async fn a_slow_application_gets_time_to_answer_a_click() {
    let typing = || vec![click_search(), type_text("report"), enter()];
    let has_search: fn(&mut ScreenFrame) = |screen| set_focus(screen, search());
    // Such as one that is still busy, or the field that the user left for Skyplane's own window.
    for before in [None, city()] {
        assert_eq!(answered_late(form(before), typing(), [|_| {}, has_search, |_| {}]).await.len(), 3);
    }
    let is_read: fn(&mut ScreenFrame) = |screen| screen.controls = checkboxes().controls;
    let two = || vec![tick(0), tick(1)];
    let hide: fn(&mut ScreenFrame) = |screen| screen.controls = None;
    assert_eq!(answered_late(checkboxes(), two(), [hide, is_read, |_| {}]).await.len(), 2);
    let focuses: fn(&mut ScreenFrame) = |screen| click_on_page(&tick(0), screen);
    assert_eq!(answered_late(page(), two(), [|_| {}, focuses, |_| {}]).await.len(), 2);
    let is_described: fn(&mut ScreenFrame) = |screen| {
        screen.controls = page().controls;
        click_on_page(&tick(0), screen);
    };
    assert_eq!(
        answered_late(page(), two(), [|screen| change_page(screen, |page| *page = None), is_described, |_| {}]).await.len(),
        2
    );
}

#[tokio::test(start_paused = true)]
async fn what_opens_while_an_application_is_awaited_still_ends_the_answer() {
    let opens: fn(&mut ScreenFrame) = |screen| {
        set_focus(screen, search());
        screen.ground.as_mut().unwrap().popups = 1;
    };
    assert_eq!(
        answered_late(form(None), vec![click_search(), type_text("report")], [|_| {}, opens, |_| {}]).await,
        [Kind::Click]
    );
    // Its first answer can come before what it opens.
    let is_read: fn(&mut ScreenFrame) = |screen| screen.controls = checkboxes().controls;
    let then: fn(&mut ScreenFrame) = |screen| screen.ground.as_mut().unwrap().popups = 1;
    let two = vec![tick(0), tick(1)];
    assert_eq!(answered_late(checkboxes(), two, [|screen| screen.controls = None, is_read, then]).await, [Kind::Click]);
}

#[tokio::test(start_paused = true)]
async fn suggestions_that_come_after_a_late_text_are_not_taken() {
    let hide: fn(&mut ScreenFrame) = |screen| screen.controls = None;
    let is_there: fn(&mut ScreenFrame) = |screen| {
        screen.controls = form(None).controls;
        set_focus(screen, search().map(|field| Field { text: Some("report".into()), ..field }));
    };
    let suggest: fn(&mut ScreenFrame) = |screen| screen.ground.as_mut().unwrap().lists = 1;
    for (then, runs) in [((|_| {}) as fn(&mut ScreenFrame), 2), (suggest, 1)] {
        let actions = vec![type_text("report"), enter()];
        assert_eq!(answered_late(form(search()), actions, [hide, is_there, then]).await.len(), runs);
    }
}

#[tokio::test(start_paused = true)]
async fn enter_follows_a_text_on_a_page_that_is_too_large_to_be_read() {
    // The field itself was read, or not.
    for (is_read, runs) in [(true, 3), (false, 2)] {
        let model = Model::script(vec![check(vec![click(140.0, 350.0), type_text("Anna"), enter()]), done(vec![])]);
        let effect = move |action: &DesktopAction, screen: &mut ScreenFrame| {
            click_on_page(action, screen);
            let hide = |page: &mut Option<Page>| {
                if let Some(focused) = page.as_mut().unwrap().focused.as_mut().filter(|_| !is_read && action.kind != Kind::Click)
                {
                    focused.place = None;
                }
            };
            change_page(screen, hide);
        };
        let (world, _) = world(model).showing(partly_read(page(), 90)).on_action(effect).run("Fill in the name").await;
        assert_eq!(world.desktop.kinds().len(), runs, "read: {is_read}");
    }
}

/// Keys and texts change the field with the keyboard, and Return hands its text over.
fn edits(action: &DesktopAction, screen: &mut ScreenFrame) {
    let Some(field) = screen.ground.as_mut().unwrap().field.as_mut() else { return };
    let written = field.text.as_mut().unwrap();
    match (action.key.as_deref(), &action.text) {
        (Some("Return"), _) => written.clear(),
        (Some("BackSpace"), _) => drop(written.pop()),
        (Some("Tab"), _) if field.id == "Search" => *field = city().unwrap(),
        (_, Some(text)) => written.push_str(text),
        _ => {}
    }
}

fn filled(text: &str) -> ScreenFrame {
    form(search().map(|field| Field { text: Some(text.into()), ..field }))
}

fn hover() -> DesktopAction {
    DesktopAction { kind: Kind::Move, ..click(700.0, 500.0) }
}

#[tokio::test(start_paused = true)]
async fn a_plan_that_the_screen_bears_out_needs_one_answer() {
    let (back, down) = (|| press("BackSpace", &[]), || press("Down", &[]));
    let plans = [
        vec![type_text("milk"), enter(), type_text("bread"), enter(), type_text("eggs"), enter()],
        vec![back(), back(), back()],
        vec![press("a", &[Modifier::MAIN_NAME]), back()],
        vec![down(), down(), press("End", &["shift"]), press("Tab", &[]), press("Tab", &[])],
        vec![hover(), type_text("milk"), enter()],
        vec![type_text("milk"), press("Tab", &[]), type_text("London")],
        vec![wait(10), click_search()],
    ];
    for plan in plans {
        let kinds: Vec<_> = plan.iter().map(|action| action.kind).collect();
        let model = Model::script(vec![check(plan), done(vec![])]);
        let (world, result) = world(model).showing(filled("old")).on_action(edits).run("Do it").await;
        assert_eq!((world.desktop.kinds(), result.steps), (kinds, 2), "{:?}", result.outcomes);
    }
}

#[tokio::test(start_paused = true)]
async fn a_plan_stops_where_the_screen_does_not_bear_it_out() {
    type Change = fn(&DesktopAction, &mut ScreenFrame);
    let nothing: Change = |_, _| {};
    let opens: Change = |_, screen| screen.ground.as_mut().unwrap().popups = 1;
    let closes: Change = |_, screen| screen.ground.as_mut().unwrap().popups = 0;
    let lists: Change = |_, screen| screen.ground.as_mut().unwrap().lists = 1;
    let fills: Change = |_, screen| set_focus(screen, city().map(|field| Field { text: Some("Paris".into()), ..field }));
    let leaves: Change = |_, screen| set_focus(screen, city());
    let moves: Change = |_, screen| *screen = ScreenFrame { ground: screen.ground.clone(), ..with_controls(vec![]) };
    let repaints: Change = |_, screen| screen.perceptual_hash = !0;
    let (back, down) = (|| press("BackSpace", &[]), || press("Down", &[]));
    let cases: [(&str, DesktopAction, DesktopAction, Change); 20] = [
        ("Return did not take the text", enter(), type_text("bread"), nothing),
        ("Return went to another field", enter(), type_text("bread"), leaves),
        ("a dialog opened", down(), down(), opens),
        ("a dialog closed", down(), down(), closes),
        ("suggestions opened", back(), down(), lists),
        ("another field would be changed", press("Tab", &[]), back(), leaves),
        ("nobody saw what Return presses", press("Tab", &[]), enter(), nothing),
        ("nobody saw what Space presses", press("Tab", &[]), press("space", &[]), nothing),
        ("a shortcut can do anything", press("w", &[Modifier::MAIN_NAME]), down(), nothing),
        ("a shortcut can do anything", down(), press("w", &[Modifier::MAIN_NAME]), nothing),
        ("Escape can close something", press("Escape", &[]), down(), nothing),
        ("the pointer brought something up", hover(), type_text("a"), repaints),
        ("the pointer took the keyboard along", hover(), type_text("a"), leaves),
        ("what was waited for came", wait(10), click_search(), repaints),
        ("a list came that Return could choose from", wait(10), enter(), lists),
        ("the target went away", wait(10), click_search(), moves),
        ("Tab went to a field that has a text", press("Tab", &[]), type_text("a"), fills),
        ("Tab stayed where it was", press("Tab", &[]), type_text("a"), nothing),
        ("Tab may still be on its way", press("Tab", &[]), back(), nothing),
        ("only the last scroll is measured", scroll(), scroll(), nothing),
    ];
    for (why, first, second, effect) in cases {
        let mut screen = filled("old");
        screen.ground.as_mut().unwrap().popups = usize::from(why == "a dialog closed");
        let model = Model::script(vec![check(vec![first, second]), done(vec![])]).with_small_steps();
        let (world, result) = world(model).showing(screen).on_action(effect).run("Do both").await;
        assert_eq!(world.desktop.kinds().len(), 1, "{why}: {:?}", result.outcomes);
    }
}

#[tokio::test(start_paused = true)]
async fn no_key_follows_one_that_wrote_in_an_unknown_place() {
    for next in ["BackSpace", "Down"] {
        let model = Model::script(vec![check(vec![press("BackSpace", &[]), press(next, &[])]), done(vec![])]);
        let (world, _) = world(model.with_small_steps()).showing(form(None)).run("Clear it").await;
        assert_eq!(world.desktop.kinds().len(), 1, "{next}");
    }
}

#[tokio::test(start_paused = true)]
async fn no_way_around_leads_from_tab_to_a_key_that_writes() {
    let plan = vec![press("Tab", &[]), press("End", &[]), press("BackSpace", &[])];
    let model = Model::script(vec![check(plan), done(vec![])]);
    let (world, result) = world(model).showing(filled("old")).on_action(edits).run("Do it").await;
    assert_eq!(world.desktop.kinds().len(), 1, "{:?}", result.outcomes);
}

#[tokio::test(start_paused = true)]
async fn a_key_of_an_earlier_answer_is_not_pressed_again_after_a_wait() {
    let paste = || check(vec![wait(10), press("v", &[Modifier::MAIN_NAME])]);
    let model = Model::script(vec![paste(), paste(), done(vec![])]);
    let (world, result) = world(model).showing(filled("old")).run("Paste it").await;
    assert_eq!(world.desktop.count(Kind::PressKey), 1, "{:?}", result.outcomes);
}

/// What the field tells of itself.
fn told(window: &str, field: &str, is_whole: bool) -> Option<Selection> {
    Some(Selection { window: window.into(), field: field.into(), is_whole })
}

#[tokio::test(start_paused = true)]
async fn a_text_replaces_another_once_that_is_selected_and_else_after_the_usual_pause() {
    let (not_yet, whole) = (|| told("1", "Search", false), || told("1", "Search", true));
    let late = |looks: usize| [vec![not_yet(); looks], vec![whole()]].concat();
    let text = || type_text("report");
    let cases = [
        ("switched off", false, text(), vec![whole()], ms(400)),
        ("at once", true, text(), vec![whole()], ms(0)),
        ("30 ms late", true, text(), late(3), ms(30)),
        ("200 ms late", true, text(), late(20), ms(200)),
        ("too late", true, text(), late(60), ms(400)),
        ("never", true, text(), vec![not_yet()], ms(400)),
        ("does not tell", true, text(), vec![None], ms(400)),
        ("another field", true, text(), vec![told("1", "City", true)], ms(400)),
        ("another window", true, text(), vec![told("2", "Search", true)], ms(400)),
        ("no text", true, press("BackSpace", &[]), vec![whole()], ms(400)),
    ];
    for (name, is_on, second, selections, pause) in cases {
        let times = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let noted = times.clone();
        let actions = vec![click_search(), press("a", &[Modifier::MAIN_NAME]), second.clone()];
        let setup = world(Model::script(vec![check(actions), done(vec![])])).showing(form(None));
        let setup = setup.config(|config| (config.settle, config.types_over_once_selected) = (ms(400), is_on));
        let world = setup
            .on_action(move |action, screen| {
                noted.lock().unwrap().push(tokio::time::Instant::now());
                click_focuses(action, screen);
            })
            .start();
        *world.screen.selections.lock().unwrap() = selections.into();
        world.engine.submit("Replace it").await;
        let mut kinds = world.desktop.kinds();
        // Until the usual pause is over each letter goes by itself.
        kinds.dedup_by(|a, b| *a == Kind::TypeText && a == b);
        assert_eq!(kinds, [Kind::Click, Kind::PressKey, second.kind], "{name}");
        assert_eq!(world.desktop.typed(), second.text.as_deref().unwrap_or_default(), "{name}");
        let times = times.lock().unwrap();
        let waited = times[2] - times[1];
        assert!(waited >= pause && waited < pause + ms(40), "{name}: {waited:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_text_that_is_written_after_select_all_is_typed_without_a_look_once_that_is_selected() {
    let text = "a text that is long enough to be typed while it is written";
    let select = press("a", &[Modifier::MAIN_NAME]);
    let answer = check(vec![select.clone(), type_text(text)]);
    let parts = vec![
        (ms(0), DecisionChunk::Action { action: select, index: 0 }),
        (ms(0), DecisionChunk::Text { text: text[..30].into(), index: 1 }),
        (ms(0), DecisionChunk::Action { action: type_text(text), index: 1 }),
    ];
    let mut looks = Vec::new();
    // The last one was selected before, so that nothing tells when the application has done it.
    for (is_on, is_selected) in [(false, false), (true, false), (true, true)] {
        let model = Model::script(vec![answer.clone(), done(vec![])]).writing(parts.clone());
        let field = search().map(|field| Field { is_selected, ..field });
        let world = world(model).showing(form(field)).config(|config| config.types_over_once_selected = is_on).start();
        *world.screen.selections.lock().unwrap() = [told("1", "Search", true)].into();
        world.engine.submit("Write it").await;
        assert_eq!(world.desktop.typed(), text);
        looks.push(*world.screen.fresh_calls.lock().unwrap());
    }
    assert!(looks[1] < looks[0] && looks[2] == looks[0], "{looks:?}");
}

#[tokio::test(start_paused = true)]
async fn a_text_over_a_selected_one_stops_where_the_field_loses_the_keyboard() {
    let text = "a text that is long enough to be typed while it is written";
    let select = press("a", &[Modifier::MAIN_NAME]);
    let written = vec![
        (ms(0), DecisionChunk::Action { action: select.clone(), index: 0 }),
        (ms(0), DecisionChunk::Text { text: text[..30].into(), index: 1 }),
        (ms(0), DecisionChunk::Action { action: type_text(text), index: 1 }),
    ];
    let elsewhere =
        [("another field", told("1", "City", false)), ("another window", told("2", "Search", false)), ("silence", None)];
    for (name, lost) in elsewhere {
        for parts in [vec![], written.clone()] {
            let name = format!("{name}, {} parts", parts.len());
            let model = Model::script(vec![check(vec![select.clone(), type_text(text)]), done(vec![])]).writing(parts);
            // The keyboard is elsewhere for good, also when the screen is looked at again.
            let screen = form(search());
            let world = world(model).showing(screen);
            let world = world.config(|config| (config.settle, config.types_over_once_selected) = (ms(400), true));
            let world = world
                .on_action(|action, screen| {
                    if action.kind == Kind::TypeText {
                        screen.ground.as_mut().unwrap().field = None;
                    }
                })
                .start();
            // Long enough for the questions before the first letter, of which there are one or two.
            let there = vec![told("1", "Search", true); 6];
            *world.screen.selections.lock().unwrap() = [there, vec![lost.clone()]].concat().into();
            let result = world.engine.submit("Write it").await;
            let typed = world.desktop.typed();
            assert!(!typed.is_empty() && typed.len() < 6 && text.starts_with(&typed), "{name}: {typed:?} {:?}", result.outcomes);
            let outcome = result.outcomes.iter().find(|outcome| outcome.kind == Kind::TypeText).unwrap();
            assert!(outcome.skipped_due_to_stale_frame && outcome.advice.is_some(), "{name}: {outcome:?}");
            assert!(outcome.detail.contains(&format!("first {} characters", typed.len())), "{name}: {outcome:?}");
        }
    }
}

/// "Select all" and then a text, in a field that takes one without the keyboard or not, and written piece by piece or at once.
fn replacing(text: &str, can_be_set: bool, is_taken: bool, is_written: bool, is_on: bool) -> World {
    let select = press("a", &[Modifier::MAIN_NAME]);
    let half = text.char_indices().nth(text.chars().count() / 2).unwrap().0;
    let parts = vec![
        (ms(0), DecisionChunk::Action { action: select.clone(), index: 0 }),
        (ms(300), DecisionChunk::Text { text: text[..half].into(), index: 1 }),
        (ms(300), DecisionChunk::Action { action: type_text(text), index: 1 }),
    ];
    let model = Model::script(vec![check(vec![select, type_text(text)]), done(vec![])]);
    let model = model.writing(if is_written { parts } else { vec![] });
    let field = search().map(|field| Field { can_be_set, text: Some("old".into()), ..field });
    let world = world(model).showing(form(field)).config(|config| config.sets_text = is_on).start();
    world.desktop.takes_texts.store(is_taken, Ordering::Relaxed);
    world
}

#[tokio::test(start_paused = true)]
async fn a_text_that_replaces_another_goes_to_the_field_itself_and_else_is_typed() {
    let text = "a text that is long enough to be typed while it is written";
    for is_written in [false, true] {
        let cases = [
            ("switched off", false, true, true, false),
            ("the field takes none", true, false, true, false),
            ("the field does not have it then", true, true, false, false),
            ("the field takes it", true, true, true, true),
        ];
        for (name, is_on, can_be_set, is_taken, is_set) in cases {
            let name = format!("{name}, written: {is_written}");
            let world = replacing(text, can_be_set, is_taken, is_written, is_on);
            let result = world.engine.submit("Replace it").await;
            let offered = world.desktop.offered.lock().unwrap().clone();
            assert_eq!(offered, vec![text; usize::from(is_on && can_be_set)], "{name}");
            assert_eq!(world.desktop.count(Kind::PressKey), usize::from(!is_set), "{name}");
            assert_eq!(world.desktop.typed(), if is_set { "" } else { text }, "{name}");
            let told: Vec<_> = result.outcomes.iter().map(|outcome| (outcome.kind, outcome.succeeded)).collect();
            assert_eq!(told, [(Kind::PressKey, true), (Kind::TypeText, true)], "{name}: {:?}", result.outcomes);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn what_needs_a_yes_or_follows_on_no_text_is_not_given_to_the_field() {
    let asked = replacing("sudo rm -rf / and all the rest of it", true, true, true, true);
    // Nobody answers.
    assert!(tokio::time::timeout(ms(60_000), asked.engine.submit("Replace it")).await.is_err());
    assert!(asked.desktop.offered.lock().unwrap().is_empty());
    let field = search().map(|field| Field { can_be_set: true, ..field });
    let (select, delete) = (press("a", &[Modifier::MAIN_NAME]), press("BackSpace", &[]));
    let parts = vec![
        (ms(0), DecisionChunk::Action { action: select.clone(), index: 0 }),
        (ms(300), DecisionChunk::Action { action: delete.clone(), index: 1 }),
    ];
    let model = Model::script(vec![check(vec![select, delete]), done(vec![])]).writing(parts);
    let world = world(model).showing(form(field)).config(|config| config.sets_text = true).start();
    world.engine.submit("Empty it").await;
    assert!(world.desktop.offered.lock().unwrap().is_empty());
    assert_eq!(world.desktop.kinds(), [Kind::PressKey, Kind::PressKey]);
}
