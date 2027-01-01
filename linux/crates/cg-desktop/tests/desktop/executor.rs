use crate::support::{CTRL, Desk, Sent, app, frame, paused, window};
use cg_core::desktop_control::{DesktopControl, MediaControl, WindowChange};
use cg_core::key_chord::Modifier;
use cg_core::models::{ActionOutcome, DesktopAction, DesktopActionKind as Kind, Ground, Point2D, Rect2D, ScreenFrame};
use cg_core::ports::{DesktopError, DesktopExecutor};
use cg_desktop::apps::Application;
use cg_desktop::executor::Executor;
use cg_desktop::input::{LEFT_BUTTON, RIGHT_BUTTON, TextUse};
use cg_desktop::media::{Media, MediaError};
use cg_desktop::paused::{PausedApp, PausedApps};
use cg_desktop::windows::{PointerPosition, Window};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

fn on(desk: Desk) -> (Arc<Desk>, Arc<Executor>) {
    let desk = Arc::new(desk);
    (desk.clone(), Arc::new(Executor::new(desk.clone(), desk.clone(), desk.pointer.subscribe(), desk, PausedApps::default())))
}

fn at(kind: Kind, x: f64, y: f64) -> DesktopAction {
    DesktopAction { x: Some(x), y: Some(y), ..DesktopAction::new(kind) }
}

async fn run(executor: &Executor, action: &DesktopAction) -> Result<ActionOutcome, DesktopError> {
    executor.execute(action, &frame(), &CancellationToken::new()).await
}

fn error(result: Result<ActionOutcome, DesktopError>) -> String {
    result.expect_err("it must fail").to_string()
}

#[tokio::test(start_paused = true)]
async fn a_click_presses_and_releases_on_the_target() {
    let (desk, executor) = on(Desk::new());
    let outcome = run(&executor, &at(Kind::Click, 200.0, 100.0)).await.unwrap();
    assert!(outcome.succeeded);
    let target = Some(Point2D::new(400.0, 200.0));
    let expected = [(Sent::Button(LEFT_BUTTON, true), target), (Sent::Button(LEFT_BUTTON, false), target)];
    assert_eq!(*desk.sent.lock().unwrap(), expected);
}

#[tokio::test(start_paused = true)]
async fn double_and_right_clicks_use_the_right_buttons() {
    let (desk, executor) = on(Desk::new());
    run(&executor, &at(Kind::DoubleClick, 200.0, 100.0)).await.unwrap();
    run(&executor, &at(Kind::RightClick, 200.0, 100.0)).await.unwrap();
    let buttons = [LEFT_BUTTON, LEFT_BUTTON, RIGHT_BUTTON];
    let expected: Vec<Sent> =
        buttons.iter().flat_map(|button| [Sent::Button(*button, true), Sent::Button(*button, false)]).collect();
    assert_eq!(desk.sent(), expected);
}

#[tokio::test(start_paused = true)]
async fn nothing_is_pressed_when_the_pointer_does_not_arrive() {
    let (desk, executor) = on(Desk { pointer_is_stuck: true, ..Desk::new() });
    let error = error(run(&executor, &at(Kind::Click, 200.0, 100.0)).await);
    assert_eq!(error, "The pointer did not reach (400, 200), so nothing was pressed.");
    assert_eq!(desk.sent(), []);
}

#[tokio::test(start_paused = true)]
async fn a_prepared_pointer_is_not_moved_again() {
    let (desk, executor) = on(Desk::new());
    let click = at(Kind::Click, 200.0, 100.0);
    assert!(executor.prepare_pointer(&click, &frame(), &CancellationToken::new()).await.unwrap());
    let moves = desk.moves.lock().unwrap().len();
    run(&executor, &click).await.unwrap();
    assert_eq!(desk.moves.lock().unwrap().len(), moves);
    assert_eq!(desk.sent().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn a_prepared_scroll_does_not_move_the_pointer_again() {
    let (desk, executor) = on(Desk::new());
    let scroll = DesktopAction { delta_y: Some(-300.0), ..at(Kind::Scroll, 200.0, 100.0) };
    assert!(executor.prepare_pointer(&scroll, &frame(), &CancellationToken::new()).await.unwrap());
    let moves = desk.moves.lock().unwrap().len();
    assert!(moves > 0);
    run(&executor, &scroll).await.unwrap();
    assert_eq!(desk.moves.lock().unwrap().len(), moves);
    assert_eq!(desk.sent().len(), 12);
}

#[tokio::test(start_paused = true)]
async fn the_application_gets_time_to_notice_the_pointer_before_a_press() {
    // The time since the pointer arrived counts, whoever spent it.
    for (looked_for, at_least) in [(0, 22), (10, 12), (50, 0)] {
        let (_, executor) = on(Desk::new());
        let click = at(Kind::Click, 200.0, 100.0);
        executor.prepare_pointer(&click, &frame(), &CancellationToken::new()).await.unwrap();
        tokio::time::sleep(Duration::from_millis(looked_for)).await;
        let start = tokio::time::Instant::now();
        run(&executor, &click).await.unwrap();
        let until_the_press = start.elapsed() - Duration::from_millis(34);
        assert_eq!(until_the_press.as_millis(), at_least, "after {looked_for} ms");
    }
}

#[tokio::test(start_paused = true)]
async fn a_prepared_click_is_refused_once_the_user_moved_the_pointer() {
    let (desk, executor) = on(Desk::new());
    let click = at(Kind::Click, 200.0, 100.0);
    executor.prepare_pointer(&click, &frame(), &CancellationToken::new()).await.unwrap();
    desk.pointer.send_replace(Some(Point2D::new(900.0, 900.0).into()));
    assert!(error(run(&executor, &click).await).contains("did not reach"));
    assert_eq!(desk.sent(), []);
}

#[tokio::test(start_paused = true)]
async fn only_pointer_actions_are_prepared() {
    let (_, executor) = on(Desk::new());
    let cancel = CancellationToken::new();
    let typing = DesktopAction { text: Some("a".into()), ..DesktopAction::new(Kind::TypeText) };
    assert!(!executor.prepare_pointer(&typing, &frame(), &cancel).await.unwrap());
}

#[tokio::test(start_paused = true)]
async fn a_drag_holds_the_button_from_start_to_end() {
    let (desk, executor) = on(Desk::new());
    let drag = DesktopAction { to_x: Some(300.0), to_y: Some(200.0), ..at(Kind::Drag, 100.0, 100.0) };
    run(&executor, &drag).await.unwrap();
    let expected = [
        (Sent::Button(LEFT_BUTTON, true), Some(Point2D::new(200.0, 200.0))),
        (Sent::Button(LEFT_BUTTON, false), Some(Point2D::new(600.0, 400.0))),
    ];
    assert_eq!(*desk.sent.lock().unwrap(), expected);
}

#[tokio::test(start_paused = true)]
async fn a_cancelled_drag_releases_the_button() {
    let (desk, executor) = on(Desk::new());
    let drag = DesktopAction { to_x: Some(300.0), to_y: Some(200.0), ..at(Kind::Drag, 100.0, 100.0) };
    let cancel = CancellationToken::new();
    let running = tokio::spawn({
        let (executor, cancel) = (executor.clone(), cancel.clone());
        async move { executor.execute(&drag, &frame(), &cancel).await }
    });
    while desk.sent().is_empty() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    cancel.cancel();
    assert!(matches!(running.await.unwrap(), Err(DesktopError::Cancelled)));
    assert_eq!(desk.sent(), [Sent::Button(LEFT_BUTTON, true), Sent::Button(LEFT_BUTTON, false)]);
}

#[tokio::test(start_paused = true)]
async fn an_interruption_from_outside_ends_a_drag_with_one_release() {
    let (desk, executor) = on(Desk::new());
    let drag = DesktopAction { to_x: Some(300.0), to_y: Some(200.0), ..at(Kind::Drag, 100.0, 100.0) };
    let running = tokio::spawn({
        let executor = executor.clone();
        async move { run(&executor, &drag).await }
    });
    while desk.sent().is_empty() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    executor.release_all_held_inputs().await;
    assert!(running.await.unwrap().is_err());
    assert_eq!(desk.sent(), [Sent::Button(LEFT_BUTTON, true), Sent::Button(LEFT_BUTTON, false)]);
}

#[tokio::test(start_paused = true)]
async fn each_stroke_is_one_press() {
    let (desk, executor) = on(Desk::new());
    let line = |y: f64| vec![Point2D::new(100.0, y), Point2D::new(200.0, y)];
    let drawing = DesktopAction { strokes: Some(vec![line(100.0), line(150.0)]), ..DesktopAction::new(Kind::DrawPath) };
    run(&executor, &drawing).await.unwrap();
    let sent = desk.sent.lock().unwrap();
    let places: Vec<_> = sent.iter().map(|(_, place)| place.unwrap()).collect();
    let expected = [(200.0, 200.0), (400.0, 200.0), (200.0, 300.0), (400.0, 300.0)].map(|(x, y)| Point2D::new(x, y));
    assert_eq!(places, expected);
}

#[tokio::test(start_paused = true)]
async fn typing_presses_each_key_in_turn() {
    let (desk, executor) = on(Desk::new());
    let typing = DesktopAction { text: Some("a\nb".into()), ..DesktopAction::new(Kind::TypeText) };
    run(&executor, &typing).await.unwrap();
    let expected: Vec<Sent> =
        ['a', '\n', 'b'].iter().flat_map(|c| [Sent::Key(*c as u32, true), Sent::Key(*c as u32, false)]).collect();
    assert_eq!(desk.sent(), expected);
}

#[tokio::test(start_paused = true)]
async fn typing_stops_when_another_window_comes_to_the_front() {
    let (desk, executor) = on(Desk { interrupt_after_keys: Some(2), ..Desk::new() });
    let typing = DesktopAction { text: Some("secret".into()), ..DesktopAction::new(Kind::TypeText) };
    assert!(matches!(run(&executor, &typing).await, Err(DesktopError::Cancelled)));
    assert_eq!(desk.sent().iter().filter(|sent| matches!(sent, Sent::Key(_, true))).count(), 2);
}

#[tokio::test(start_paused = true)]
async fn text_the_layout_cannot_type_is_refused_as_a_whole() {
    let (desk, executor) = on(Desk::new());
    let typing = DesktopAction { text: Some("caf\u{e9}".into()), ..DesktopAction::new(Kind::TypeText) };
    assert!(error(run(&executor, &typing).await).contains("Nothing was typed"));
    assert_eq!(desk.sent(), []);
}

#[tokio::test(start_paused = true)]
async fn an_emoji_that_no_key_types_is_left_out_and_told() {
    let (desk, executor) = on(Desk::new());
    let (typed, result) = type_pieces(&executor, &["a😀", "b"]).await;
    assert_eq!((typed, result.is_ok()), (3, true));
    let expected: Vec<Sent> = ['a', 'b'].iter().flat_map(|c| [Sent::Key(*c as u32, true), Sent::Key(*c as u32, false)]).collect();
    assert_eq!((desk.sent(), executor.left_out("a😀b")), (expected, "😀".to_owned()));

    // A letter up there is part of a word.
    let (_, result) = type_pieces(&executor, &["a𠮷"]).await;
    assert!(result.is_err());
}

async fn type_pieces(executor: &Executor, pieces: &[&str]) -> (usize, Result<(), DesktopError>) {
    let (sender, receiver) = mpsc::unbounded_channel();
    pieces.iter().for_each(|piece| sender.send((*piece).to_owned()).unwrap());
    drop(sender);
    executor.type_pieces(receiver, &frame(), &CancellationToken::new()).await
}

#[tokio::test(start_paused = true)]
async fn a_text_is_typed_as_it_comes_and_counted() {
    let (desk, executor) = on(Desk { text_use: TextUse::Always, ..Desk::new() });
    let (typed, result) = type_pieces(&executor, &["ab", "", "\u{e9}"]).await;
    assert_eq!((typed, result.is_ok()), (3, true));
    assert_eq!(desk.sent(), ["a", "b", "\u{e9}"].map(|text| Sent::Text(text.into())));

    // It tells how much of it is there, whatever stopped it.
    let (_, executor) = on(Desk::new());
    let (typed, result) = type_pieces(&executor, &["ab", "c\u{e9}", "d"]).await;
    assert_eq!(typed, 2);
    assert!(result.unwrap_err().to_string().ends_with("Only the first 2 characters were typed."));

    let (_, executor) = on(Desk { interrupt_after_keys: Some(2), ..Desk::new() });
    let (typed, result) = type_pieces(&executor, &["ab", "cd"]).await;
    assert_eq!((typed, matches!(result, Err(DesktopError::Cancelled))), (2, true));
}

#[tokio::test(start_paused = true)]
async fn typing_that_waits_for_more_text_can_be_stopped() {
    let (desk, executor) = on(Desk { text_use: TextUse::Always, ..Desk::new() });
    let ((sender, receiver), cancel) = (mpsc::unbounded_channel(), CancellationToken::new());
    sender.send("a".to_owned()).unwrap();
    let seen = frame();
    let (stop, end) = (cancel.clone(), executor.type_pieces(receiver, &seen, &cancel));
    let (_, (typed, result)) = tokio::join!(
        async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            stop.cancel();
        },
        end
    );
    assert_eq!((typed, matches!(result, Err(DesktopError::Cancelled))), (1, true));
    assert_eq!(desk.sent().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn only_what_the_layout_lacks_is_sent_as_text() {
    let (desk, executor) = on(Desk { text_use: TextUse::MissingKeys, ..Desk::new() });
    let typing = DesktopAction { text: Some("a\u{e9}".into()), ..DesktopAction::new(Kind::TypeText) };
    run(&executor, &typing).await.unwrap();
    let a = 'a' as u32;
    assert_eq!(desk.sent(), [Sent::Key(a, true), Sent::Key(a, false), Sent::Text("\u{e9}".into())]);
}

#[tokio::test(start_paused = true)]
async fn a_desktop_that_takes_text_well_gets_keys_only_for_new_lines() {
    let (desk, executor) = on(Desk { text_use: TextUse::Always, ..Desk::new() });
    let typing = DesktopAction { text: Some("a\n\u{e9}".into()), ..DesktopAction::new(Kind::TypeText) };
    run(&executor, &typing).await.unwrap();
    let line = '\n' as u32;
    let text = |text: &str| Sent::Text(text.into());
    assert_eq!(desk.sent(), [text("a"), Sent::Key(line, true), Sent::Key(line, false), text("\u{e9}")]);
}

#[tokio::test(start_paused = true)]
async fn a_chord_holds_its_modifiers_around_the_key() {
    let (desk, executor) = on(Desk::new());
    let press = DesktopAction { key: Some("s".into()), modifiers: vec!["cmd".into()], ..DesktopAction::new(Kind::PressKey) };
    run(&executor, &press).await.unwrap();
    let s = 's' as u32;
    assert_eq!(desk.sent(), [Sent::Key(CTRL, true), Sent::Key(s, true), Sent::Key(s, false), Sent::Key(CTRL, false)]);
}

#[tokio::test(start_paused = true)]
async fn a_click_holds_its_modifiers_around_the_button() {
    let (desk, executor) = on(Desk::new());
    let click = DesktopAction { x: Some(10.0), y: Some(10.0), modifiers: vec!["cmd".into()], ..DesktopAction::new(Kind::Click) };
    run(&executor, &click).await.unwrap();
    let sent = desk.sent();
    let [.., held, down, up, released] = &sent[..] else { panic!("{sent:?}") };
    assert_eq!((held, released), (&Sent::Key(CTRL, true), &Sent::Key(CTRL, false)));
    assert!(matches!((down, up), (Sent::Button(_, true), Sent::Button(_, false))), "{sent:?}");
}

/// How far each step of a scroll went.
async fn steps(scroll: DesktopAction) -> Vec<(f64, f64)> {
    let (desk, executor) = on(Desk::new());
    run(&executor, &scroll).await.unwrap();
    let step = |sent| if let Sent::Scroll(x, y) = sent { (x, y) } else { panic!("{sent:?} is no scroll") };
    desk.sent().into_iter().map(step).collect()
}

#[tokio::test(start_paused = true)]
async fn a_scroll_starts_gently_and_goes_as_far_as_the_picture_says() {
    let steps = steps(DesktopAction { delta_y: Some(-300.0), ..DesktopAction::new(Kind::Scroll) }).await;
    // The picture is half as large as the screen.
    assert_eq!(steps.iter().map(|(_, y)| y).sum::<f64>(), 600.0);
    assert!(steps.iter().all(|(x, y)| *x == 0.0 && *y > 0.0 && y.fract() == 0.0), "{steps:?}");
    assert!(steps[0].1 < steps[steps.len() / 2].1, "{steps:?}");
}

#[tokio::test(start_paused = true)]
async fn a_scroll_to_the_side_does_not_go_down() {
    let steps = steps(DesktopAction { delta_x: Some(-100.0), ..DesktopAction::new(Kind::Scroll) }).await;
    assert_eq!(steps.iter().map(|(x, _)| x).sum::<f64>(), 200.0);
    assert!(steps.iter().all(|(_, y)| *y == 0.0), "{steps:?}");
}

#[tokio::test(start_paused = true)]
async fn zooming_scrolls_with_the_modifier_held() {
    let (desk, executor) = on(Desk::new());
    let zoom =
        DesktopAction { delta_y: Some(120.0), modifiers: vec![Modifier::MAIN_NAME.into()], ..DesktopAction::new(Kind::Scroll) };
    run(&executor, &zoom).await.unwrap();
    let sent = desk.sent();
    assert_eq!((sent.first(), sent.last()), (Some(&Sent::Key(CTRL, true)), Some(&Sent::Key(CTRL, false))));
    assert_eq!(sent[1..sent.len() - 1], vec![Sent::Scroll(0.0, -20.0); 6]);
}

fn open(name: &str) -> DesktopAction {
    DesktopAction { app_name: Some(name.into()), ..DesktopAction::new(Kind::OpenApp) }
}

#[tokio::test(start_paused = true)]
async fn an_application_is_started_only_if_it_has_no_window() {
    let (desk, executor) = on(Desk::new());
    run(&executor, &open("Dolphin")).await.unwrap();
    assert_eq!(*desk.opened.lock().unwrap(), ["org.kde.dolphin"]);
    run(&executor, &open("Kate")).await.unwrap();
    assert_eq!(*desk.opened.lock().unwrap(), ["org.kde.dolphin"]);
    assert_eq!(desk.desktop.borrow().front().unwrap().app_id, "org.kde.kate");
}

#[tokio::test(start_paused = true)]
async fn unknown_applications_are_reported() {
    let (desk, executor) = on(Desk::new());
    assert!(error(run(&executor, &open("Photoshop")).await).contains("Photoshop"));
    assert!(desk.opened.lock().unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn web_addresses_open_in_the_browser() {
    let (desk, executor) = on(Desk::new());
    run(&executor, &open("https://kde.org")).await.unwrap();
    assert_eq!(*desk.opened.lock().unwrap(), ["https://kde.org"]);
}

#[tokio::test(start_paused = true)]
async fn a_web_address_brings_the_browser_to_the_front() {
    let browser = || Desk { browser: Some(app("org.mozilla.firefox", "Firefox")), ..Desk::new() };
    let (desk, executor) = on(browser());
    desk.desktop.send_modify(|desktop| desktop.windows.insert(0, window("web", "org.mozilla.firefox")));
    run(&executor, &open("https://kde.org")).await.unwrap();
    assert_eq!(desk.desktop.borrow().front().unwrap().id, "web");

    assert_eq!(executor.browser().await.as_deref(), Some("Firefox"));

    let (_, executor) = on(browser());
    let outcome = run(&executor, &open("https://kde.org")).await.unwrap();
    assert_eq!(outcome.detail, "Opened URL https://kde.org, but Firefox did not come to the front");
}

/// Kate in front of the browser.
fn with_browser() -> Desk {
    let desk = Desk { browser: Some(app("org.mozilla.firefox", "Firefox")), ..Desk::new() };
    desk.desktop.send_modify(|desktop| desktop.windows.insert(0, window("web", "org.mozilla.firefox")));
    desk
}

fn in_front(desk: &Desk) -> String {
    desk.desktop.borrow().front.clone().unwrap()
}

#[tokio::test(start_paused = true)]
async fn the_window_from_before_comes_back_over_what_was_opened() {
    for (name, front) in [("Dolphin", "started"), ("https://kde.org", "web")] {
        let (desk, executor) = on(with_browser());
        let way = executor.way_back(&open(name)).await.unwrap();
        run(&executor, &open(name)).await.unwrap();
        assert_eq!(in_front(&desk), front);
        executor.go_back(&way).await;
        assert_eq!(in_front(&desk), "1", "{name}");
        assert_eq!(desk.desktop.borrow().windows.iter().filter(|window| window.id == front).count(), 1, "it stays open");
    }
}

#[tokio::test(start_paused = true)]
async fn there_is_no_way_back_from_what_is_in_front_or_not_known() {
    let (desk, executor) = on(with_browser());
    desk.show("web", "org.mozilla.firefox");
    assert_eq!(executor.way_back(&open("https://kde.org")).await, None, "it opens over the page that is in front");
    assert!(executor.way_back(&open("Dolphin")).await.is_some());
    desk.show("1", "org.kde.kate");
    assert_eq!(executor.way_back(&open("Kate")).await, None, "its next window would look like the one to go back from");
    assert_eq!(executor.way_back(&open("Photoshop")).await, None);
    desk.show("empty", "backdrop");
    assert_eq!(executor.way_back(&open("Dolphin")).await, None, "the desktop cannot cover it again");
    desk.desktop.send_modify(|desktop| desktop.front = None);
    assert_eq!(executor.way_back(&open("Dolphin")).await, None, "nobody knows what was in front");
    let (_, executor) = on(Desk::new());
    assert_eq!(executor.way_back(&open("https://kde.org")).await, None, "nobody knows what the browser is");
}

#[tokio::test(start_paused = true)]
async fn a_program_that_starts_late_does_not_stay_in_front() {
    let (desk, executor) = on(Desk::new());
    let way = executor.way_back(&open("Dolphin")).await.unwrap();
    executor.go_back(&way).await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    desk.show("late", "org.kde.dolphin");
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(in_front(&desk), "1");
    desk.show("late", "org.kde.dolphin");
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(in_front(&desk), "late", "the user can go there");
}

#[tokio::test(start_paused = true)]
async fn the_user_keeps_the_window_they_went_to() {
    let (desk, executor) = on(Desk::new());
    let way = executor.way_back(&open("Dolphin")).await.unwrap();
    run(&executor, &open("Dolphin")).await.unwrap();
    desk.show("other", "org.gnome.Calculator");
    executor.go_back(&way).await;
    assert_eq!(in_front(&desk), "other");

    // The same while the program is still starting.
    let (desk, executor) = on(Desk::new());
    let way = executor.way_back(&open("Dolphin")).await.unwrap();
    executor.go_back(&way).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    desk.show("other", "org.gnome.Calculator");
    tokio::time::sleep(Duration::from_millis(100)).await;
    desk.show("late", "org.kde.dolphin");
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(in_front(&desk), "late");
}

#[tokio::test(start_paused = true)]
async fn what_the_user_asks_for_next_stays_in_front() {
    let (desk, executor) = on(Desk::new());
    let way = executor.way_back(&open("Dolphin")).await.unwrap();
    executor.go_back(&way).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    run(&executor, &open("Dolphin")).await.unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(in_front(&desk), "started");
}

#[tokio::test(start_paused = true)]
async fn the_user_takes_over_by_moving_the_mouse_after_a_click() {
    let (desk, executor) = on(Desk::new());
    let takeover = tokio::spawn({
        let executor = executor.clone();
        async move { executor.user_takes_over().await }
    });
    run(&executor, &at(Kind::Click, 200.0, 100.0)).await.unwrap();
    desk.pointer.send_replace(Some(Point2D::new(405.0, 200.0).into()));
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(!takeover.is_finished(), "a nudge is no takeover");
    desk.pointer.send_replace(Some(Point2D::new(500.0, 200.0).into()));
    tokio::time::timeout(Duration::from_secs(1), takeover).await.expect("a takeover").unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_grab_still_counts_when_focus_returns_the_pointer_before_the_next_read() {
    let (desk, executor) = on(Desk::new());
    run(&executor, &at(Kind::Click, 200.0, 100.0)).await.unwrap();
    // Publish both moves without yielding. The watcher sees only the return to the click target.
    desk.pointer.send_replace(Some(Point2D::new(500.0, 200.0).into()));
    desk.pointer.send_replace(Some(PointerPosition { at: Point2D::new(400.0, 200.0), warp_offset: (-100.0, 0.0) }));
    tokio::time::timeout(Duration::from_secs(1), executor.user_takes_over()).await.expect("a takeover");
}

#[tokio::test(start_paused = true)]
async fn focus_warps_do_not_mask_a_grab_after_repeated_clicks() {
    let (desk, executor) = on(Desk::new());
    let takeover = tokio::spawn({
        let executor = executor.clone();
        async move { executor.user_takes_over().await }
    });
    // The second click starts with the offset from the first focus change.
    for (window, warp_offset) in [(1300.0, (900.0, 300.0)), (900.0, (1400.0, 600.0))] {
        run(&executor, &at(Kind::Click, 200.0, 100.0)).await.unwrap();
        desk.pointer.send_replace(Some(PointerPosition { at: Point2D::new(window, 500.0), warp_offset }));
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!takeover.is_finished(), "the pointer followed the focus");
    }
    desk.pointer.send_replace(Some(PointerPosition { at: Point2D::new(930.0, 500.0), warp_offset: (1400.0, 600.0) }));
    tokio::time::timeout(Duration::from_secs(1), takeover).await.expect("a takeover").unwrap();
}

#[tokio::test(start_paused = true)]
async fn cursor_travel_samples_the_preference_for_each_click() {
    let desk = Arc::new(Desk::new());
    let (motion, reduced) = tokio::sync::watch::channel(false);
    let executor = Executor::new(desk.clone(), desk.clone(), desk.pointer.subscribe(), desk.clone(), PausedApps::default())
        .with_reduced_motion(reduced);
    for (still, x) in [(false, 400.0), (true, 100.0), (false, 400.0)] {
        motion.send_replace(still);
        desk.moves.lock().unwrap().clear();
        run(&executor, &at(Kind::Click, x, 100.0)).await.unwrap();
        let target = Point2D::new(2.0 * x, 200.0);
        let moves = desk.moves.lock().unwrap();
        assert_eq!(moves.last(), Some(&target));
        assert_eq!(moves.iter().all(|p| *p == target), still);
        assert_eq!(desk.sent.lock().unwrap().iter().rev().nth(1), Some(&(Sent::Button(LEFT_BUTTON, true), Some(target))));
    }
}

/// Changes the window in front, which the model saw as `seen`.
async fn change(desk: Desk, seen: &str, change: WindowChange) -> (Arc<Desk>, ActionOutcome) {
    let (desk, executor) = on(desk);
    let control = Some(DesktopControl::Window(change));
    let action = DesktopAction { control, ..DesktopAction::new(Kind::Control) };
    let frame = ScreenFrame { ground: Some(Ground { window: seen.into(), ..Ground::default() }), ..frame() };
    let outcome = executor.execute(&action, &frame, &CancellationToken::new()).await.unwrap();
    (desk, outcome)
}

#[tokio::test(start_paused = true)]
async fn a_window_has_changed_once_the_desktop_reports_it() {
    let (_, outcome) = change(Desk::new(), "1", WindowChange::Maximize).await;
    assert!(outcome.succeeded, "{}", outcome.detail);
    let (desk, outcome) = change(Desk::new(), "1", WindowChange::Close).await;
    assert!(outcome.succeeded && desk.desktop.borrow().windows.is_empty(), "{}", outcome.detail);

    // One that closes late must not make the model close the window behind it.
    for (asked, may_try_again) in [(WindowChange::Maximize, true), (WindowChange::Close, false), (WindowChange::Minimize, false)]
    {
        let (_, outcome) = change(Desk { windows_are_stuck: true, ..Desk::new() }, "1", asked).await;
        assert_eq!((outcome.succeeded, outcome.safe_to_replan), (false, may_try_again), "{}", outcome.detail);
    }
}

#[tokio::test(start_paused = true)]
async fn only_the_window_that_was_seen_is_changed() {
    let (desk, outcome) = change(Desk::new(), "another", WindowChange::Close).await;
    assert!(!outcome.succeeded && outcome.safe_to_replan);
    assert_eq!(desk.desktop.borrow().windows.len(), 1);
}

#[tokio::test(start_paused = true)]
async fn only_what_the_desktop_can_do_is_promised() {
    let window = DesktopControl::Window;
    let (desk, executor) = on(Desk::new());
    assert!(executor.can(window(WindowChange::Maximize)).await);
    assert!(!executor.can(window(WindowChange::Minimize)).await);
    assert!(!executor.can(DesktopControl::Media(MediaControl::Pause)).await, "it has no players");
    desk.show("0", "backdrop");
    assert!(!executor.can(window(WindowChange::Close)).await, "the desktop itself is no window");
}

struct Failing(MediaError);

#[async_trait::async_trait]
impl Media for Failing {
    async fn can(&self, _: MediaControl, _: &PausedApps) -> bool {
        true
    }
    async fn control(&self, _: MediaControl, _: &PausedApps) -> Result<String, MediaError> {
        Err(self.0.clone())
    }
}

#[tokio::test]
async fn a_player_that_may_have_done_it_is_not_asked_again() {
    let next = DesktopAction { control: Some(DesktopControl::Media(MediaControl::Next)), ..DesktopAction::new(Kind::Control) };
    for (error, may_try_again) in
        [(MediaError::Unchanged("it refused".into()), true), (MediaError::Unclear("no answer".into()), false)]
    {
        let desk = Arc::new(Desk::default());
        let executor = Executor::new(desk.clone(), desk.clone(), desk.pointer.subscribe(), desk, PausedApps::default());
        let outcome = run(&executor.with_media(Some(Arc::new(Failing(error)))), &next).await.unwrap();
        assert_eq!((outcome.succeeded, outcome.safe_to_replan), (false, may_try_again));
    }
}

/// An executor that keeps out of the application with this id.
fn without(id: &str, name: &str, desk: Desk) -> (Arc<Desk>, Executor) {
    let desk = Arc::new(desk);
    let executor = Executor::new(
        desk.clone(),
        desk.clone(),
        desk.pointer.subscribe(),
        desk.clone(),
        paused(&[(id, name)]).subscribe().into(),
    );
    (desk, executor)
}

#[tokio::test(start_paused = true)]
async fn a_paused_app_gets_no_input() {
    let (desk, executor) = without("org.kde.kate", "Kate", Desk::new());
    let typing = DesktopAction { text: Some("a".into()), ..DesktopAction::new(Kind::TypeText) };
    let key = DesktopAction { key: Some("a".into()), ..DesktopAction::new(Kind::PressKey) };
    let close = DesktopAction { control: Some(DesktopControl::Window(WindowChange::Close)), ..DesktopAction::new(Kind::Control) };
    for action in [at(Kind::Click, 200.0, 100.0), at(Kind::Scroll, 200.0, 100.0), typing, key, close] {
        assert!(error(run(&executor, &action).await).starts_with("Kate is in front"), "{:?}", action.kind);
    }
    let click = at(Kind::Click, 200.0, 100.0);
    assert!(executor.prepare_pointer(&click, &frame(), &CancellationToken::new()).await.is_err());
    let (pieces, inbox) = mpsc::unbounded_channel();
    pieces.send("abc".into()).unwrap();
    drop(pieces);
    assert!(matches!(executor.type_pieces(inbox, &frame(), &CancellationToken::new()).await, (0, Err(_))));
    assert_eq!((desk.sent().len(), desk.moves.lock().unwrap().len(), desk.desktop.borrow().windows.len()), (0, 0, 1));
}

#[tokio::test(start_paused = true)]
async fn a_paused_app_is_not_opened_but_others_are() {
    let open = |name: &str| DesktopAction { app_name: Some(name.into()), ..DesktopAction::new(Kind::OpenApp) };
    let browser = Some(app("firefox", "Firefox"));
    let (desk, executor) = without("org.kde.dolphin", "Dolphin", Desk { browser: browser.clone(), ..Desk::new() });
    assert!(error(run(&executor, &open("Dolphin")).await).contains("one of your paused apps"));
    assert!(run(&executor, &open("Kate")).await.is_ok());
    assert!(run(&executor, &open("https://example.com")).await.is_ok());
    assert_eq!(*desk.opened.lock().unwrap(), ["https://example.com"]);
    let (desk, executor) = without("firefox", "Firefox", Desk { browser, ..Desk::new() });
    assert!(error(run(&executor, &open("https://example.com")).await).contains("Firefox"));
    assert!(desk.opened.lock().unwrap().is_empty());
    // Which one it is may not be known.
    let (desk, executor) = without("firefox", "Firefox", Desk::new());
    assert!(error(run(&executor, &open("https://example.com")).await).contains("cannot tell"));
    assert!(desk.opened.lock().unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn another_entry_of_a_paused_program_does_not_open_it() {
    let entry = |id: &str, name: &str| Application { window_class: Some("tool".into()), ..app(id, name) };
    let desk = Arc::new(Desk { installed: vec![entry("tool-new-window", "Tool Window")], ..Desk::new() });
    let list = watch::Sender::new(vec![PausedApp::from(&entry("tool-main", "Tool"))]);
    let executor = Executor::new(desk.clone(), desk.clone(), desk.pointer.subscribe(), desk.clone(), list.subscribe().into());
    let open = DesktopAction { app_name: Some("Tool Window".into()), ..DesktopAction::new(Kind::OpenApp) };
    assert!(error(run(&executor, &open).await).contains("paused"));
    assert!(desk.opened.lock().unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_paused_app_is_not_brought_back_to_the_front() {
    let (desk, executor) = without("org.kde.kate", "Kate", Desk::new());
    let open = DesktopAction { app_name: Some("Dolphin".into()), ..DesktopAction::new(Kind::OpenApp) };
    let way = executor.way_back(&open).await.unwrap();
    run(&executor, &open).await.unwrap();
    executor.go_back(&way).await;
    assert_eq!(desk.desktop.borrow().front.as_deref(), Some("started"));
}

/// It may be in the way of the pointer, or take the keys at any moment.
#[tokio::test(start_paused = true)]
async fn a_paused_app_beside_the_front_window_stops_a_text_however_it_comes() {
    let beside = Window { content: Some(Rect2D::new(950.0, 100.0, 400.0, 600.0)), ..window("2", "org.kde.dolphin") };
    let (desk, executor) = without("org.kde.dolphin", "Dolphin", Desk::new());
    desk.desktop.send_modify(|desktop| desktop.windows.insert(0, beside));
    let typing = DesktopAction { text: Some("a".into()), ..DesktopAction::new(Kind::TypeText) };
    assert!(error(run(&executor, &typing).await).starts_with("Dolphin is open on this screen"));
    let (pieces, inbox) = mpsc::unbounded_channel();
    pieces.send("abc".into()).unwrap();
    drop(pieces);
    assert!(matches!(executor.type_pieces(inbox, &frame(), &CancellationToken::new()).await, (0, Err(_))));
    assert!(desk.sent().is_empty());
}

#[tokio::test(start_paused = true)]
async fn the_pointer_is_prepared_for_a_drag_whose_points_are_only_its_ends() {
    let (_, executor) = on(Desk::new());
    let ends = vec![Point2D::new(200.0, 100.0), Point2D::new(300.0, 100.0)];
    let drag = DesktopAction { to_x: Some(300.0), to_y: Some(100.0), points: Some(ends), ..at(Kind::Drag, 200.0, 100.0) };
    assert!(matches!(executor.prepare_pointer(&drag, &frame(), &CancellationToken::new()).await, Ok(true)));
}
