//! Scripts of the model, on a desktop of plain values. A script runs on a thread of its own, so these tests take
//! real time.

use crate::support::{Desk, Sent, frame, window};
use async_trait::async_trait;
use cg_core::clock::monotonic_ms;
use cg_core::coordinates::ImageMapping;
use cg_core::models::{ActionOutcome, DesktopAction, DesktopActionKind, Ground, Point2D, Rect2D, ScreenFrame};
use cg_core::ports::{DesktopError, DesktopExecutor, Sharing, SharingError};
use cg_desktop::accessibility::{Inspector, Outline};
use cg_desktop::capture::{Picture, Pictures, PixelOrder, RawPicture, Screen};
use cg_desktop::input::LEFT_BUTTON;
use cg_desktop::paused::PausedApps;
use cg_desktop::session::{Access, Gate, Grant, SharedDesktop};
use cg_desktop::windows::Window;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::watch;
use tokio::time::sleep;
use tokio_util::sync::CancellationToken;

const RED: [u8; 3] = [220, 30, 40];
const GREEN: [u8; 3] = [30, 200, 60];
/// In pictures, which are half as large as the screen. The window goes from 50, 50 to 450, 350.
const SQUARE: Point2D = Point2D::new(200.0, 150.0);
/// The time limit of a script that is to end before it, also on a busy machine.
const PLENTY_MS: i64 = 60_000;

#[derive(Default)]
struct Shown {
    pictures: watch::Sender<Option<Arc<Picture>>>,
    password: AtomicBool,
}

impl Shown {
    /// Shows a dark screen, with squares of 40 x 40 around these places.
    fn show(&self, squares: &[([u8; 3], Point2D)]) {
        // Painting takes long on a busy machine, and the squares are where they were before it.
        self.show_as_of(monotonic_ms(), squares);
    }

    /// Shows where the squares were at `taken_at`.
    fn show_as_of(&self, taken_at: f64, squares: &[([u8; 3], Point2D)]) {
        let mut pixels = [50, 50, 50, 0].repeat(960 * 540);
        for ([red, green, blue], middle) in squares {
            for y in middle.y as usize - 20..middle.y as usize + 20 {
                for x in middle.x as usize - 20..middle.x as usize + 20 {
                    pixels[(y * 960 + x) * 4..][..3].copy_from_slice(&[*blue, *green, *red]);
                }
            }
        }
        let raw = RawPicture { width: 960, height: 540, stride: 960 * 4, order: PixelOrder::Bgrx, pixels: &pixels };
        self.pictures.send_replace(Picture::new(raw, taken_at).map(Arc::new));
    }
}

impl Screen for Shown {
    fn pictures(&self, _: Rect2D) -> Option<Pictures> {
        Some(self.pictures.subscribe())
    }
}

#[async_trait]
impl Inspector for Shown {
    async fn password_has_focus(&self) -> bool {
        self.password.load(Ordering::Relaxed)
    }

    async fn outline(&self, _: &Window, _: ImageMapping<'_>) -> Outline {
        Outline::default()
    }
}

struct Always;

#[async_trait]
impl Grant for Always {
    async fn ended(&self) {
        std::future::pending().await
    }

    async fn close(&self) {}
}

struct User(Arc<Desk>, Arc<Shown>);

#[async_trait]
impl Gate for User {
    async fn open(&self) -> Result<Access, SharingError> {
        let Self(desk, shown) = self;
        Ok(Access {
            windows: desk.clone(),
            pointer: desk.pointer.subscribe(),
            input: desk.clone(),
            screen: shown.clone(),
            inspector: shown.clone(),
            programs: desk.clone(),
            media: None,
            user_input: None,
            grant: Box::new(Always),
        })
    }
}

/// A desktop with one window in front, where a script can run.
struct Game {
    desk: Arc<Desk>,
    shown: Arc<Shown>,
    desktop: SharedDesktop,
    cancel: CancellationToken,
}

impl Game {
    async fn new() -> Self {
        Self::on(Desk::new()).await
    }

    async fn on(desk: Desk) -> Self {
        let (desk, shown) = (Arc::new(desk), Arc::new(Shown::default()));
        let desktop = SharedDesktop::new(User(desk.clone(), shown.clone()), PausedApps::default());
        desktop.start().await.unwrap();
        shown.show(&[]);
        Self { desk, shown, desktop, cancel: CancellationToken::new() }
    }

    async fn run(&self, source: &str, limit_ms: i64) -> Result<ActionOutcome, DesktopError> {
        let script = DesktopActionKind::RunScript;
        let action = DesktopAction { text: Some(source.into()), duration_ms: Some(limit_ms), ..DesktopAction::new(script) };
        self.desktop.execute(&action, &seen(), &self.cancel).await
    }

    /// The outcome of a script that comes to its end by itself.
    async fn finished(&self, source: &str) -> String {
        let outcome = self.run(source, PLENTY_MS).await.unwrap();
        assert!(outcome.succeeded && outcome.detail.starts_with("The script ended"), "{}", outcome.detail);
        outcome.detail
    }

    async fn first_click(&self) {
        let clicked = async {
            while self.clicks().is_empty() {
                sleep(Duration::from_millis(1)).await;
            }
        };
        tokio::time::timeout(Duration::from_millis(PLENTY_MS as u64), clicked).await.expect("a click");
    }

    /// What was wrong with a script.
    async fn broken(&self, source: &str) -> String {
        let outcome = self.run(source, PLENTY_MS).await.unwrap();
        assert!(!outcome.succeeded && outcome.safe_to_replan, "{}", outcome.detail);
        outcome.detail
    }

    /// Where the button went down, in pixels of the picture.
    fn clicks(&self) -> Vec<Point2D> {
        let sent = self.desk.sent.lock().unwrap();
        let presses = sent.iter().filter(|(sent, _)| *sent == Sent::Button(LEFT_BUTTON, true));
        presses.map(|(_, at)| at.map(|at| Point2D::new(at.x / 2.0, at.y / 2.0)).unwrap()).collect()
    }

    fn is_released(&self) -> bool {
        let sent = self.desk.sent();
        let count = |wanted: bool| {
            sent.iter().filter(|sent| matches!(sent, Sent::Button(_, down) | Sent::Key(_, down) if *down == wanted)).count()
        };
        count(true) == count(false)
    }
}

/// What the model saw when it wrote the script.
fn seen() -> ScreenFrame {
    ScreenFrame { ground: Some(Ground { window: "1".into(), popups: 0, lists: 0, field: None }), ..frame() }
}

/// Checks that something can be done within `limit`. Any one try can take long on a busy machine, so only
/// one of several has to be quick enough.
async fn assert_quick(what: &str, limit: Duration, attempt: impl AsyncFn() -> Duration) {
    let mut took = Vec::new();
    for _ in 0..10 {
        took.push(attempt().await);
        if took.last().is_some_and(|took| *took < limit) {
            return;
        }
    }
    panic!("{what} never took less than {limit:?}: {took:?}");
}

async fn after(milliseconds: u64, then: impl FnOnce()) {
    sleep(Duration::from_millis(milliseconds)).await;
    then();
}

#[tokio::test]
async fn a_script_clicks_as_soon_as_a_spot_has_the_colour() {
    // It takes a few milliseconds. The limit is still less than a normal click takes.
    assert_quick("the click", Duration::from_millis(250), async || {
        let game = Game::new().await;
        let source = "if waitForColor(200, 150, 'green') then click(200, 150) end";
        let (_, took) = tokio::join!(game.finished(source), async {
            after(100, || game.shown.show(&[(RED, SQUARE)])).await;
            after(100, || assert_eq!(game.clicks(), [], "red is not green")).await;
            let shown_at = Instant::now();
            game.shown.show(&[(GREEN, SQUARE)]);
            game.first_click().await;
            shown_at.elapsed()
        });
        assert_eq!(game.clicks(), [SQUARE]);
        assert!(game.is_released());
        took
    })
    .await;
}

#[tokio::test]
async fn a_script_reacts_to_any_change_of_a_spot() {
    let game = Game::new().await;
    let (said, ()) = tokio::join!(
        game.finished("print(waitForChange(180, 130, 40, 40, {timeout = 100}))"),
        after(50, || game.shown.show(&[(RED, Point2D::new(400.0, 300.0))]))
    );
    assert!(said.ends_with("It printed: false"), "a change elsewhere does not count: {said}");
    // The spot goes on changing, since nobody can tell when the script begins to wait.
    tokio::select! {
        _ = game.finished("if waitForChange(180, 130, 40, 40) then click(300, 200) end") => {}
        () = async {
            loop {
                after(50, || game.shown.show(&[(RED, SQUARE)])).await;
                after(50, || game.shown.show(&[])).await;
            }
        } => unreachable!(),
    }
    assert_eq!(game.clicks(), [Point2D::new(300.0, 200.0)]);
}

#[tokio::test]
async fn a_script_finds_a_colour_and_clicks_it_once() {
    let game = Game::new().await;
    game.shown.show(&[(RED, SQUARE), (RED, Point2D::new(700.0, 150.0))]);
    let source = "local first = find('red')
        click(first)
        print(first.width, first.height, find('red') == nil, find('#1EC83C', {timeout = 50}))";
    let said = game.finished(source).await;
    assert!(said.ends_with("40 40 true nil"), "what was just hit is still on the screen: {said}");
    let clicks = game.clicks();
    assert_eq!(clicks.len(), 1);
    assert!(clicks[0].distance(SQUARE) <= 1.0, "it looks in the window only: {clicks:?}");
}

#[tokio::test]
async fn a_search_of_a_larger_area_stays_in_the_window() {
    let game = Game::new().await;
    // Together the two outside are the larger thing.
    game.shown.show(&[(RED, SQUARE), (RED, Point2D::new(700.0, 150.0)), (RED, Point2D::new(740.0, 150.0))]);
    game.finished("click(find('red', {x = 0, y = 0, width = 960, height = 540}))").await;
    let clicks = game.clicks();
    assert!(clicks.len() == 1 && clicks[0].distance(SQUARE) <= 1.0, "{clicks:?}");
    let detail = game.broken("find('red', {x = 600, y = 100, width = 200, height = 100})").await;
    assert!(detail.contains("that area is outside the window"), "{detail}");
}

#[tokio::test]
async fn a_search_ends_in_time_when_pictures_come_faster_than_it_looks() {
    let game = Game::new().await;
    let (shown, stop) = (game.shown.clone(), CancellationToken::new());
    let screen = std::thread::spawn({
        let stop = stop.clone();
        move || {
            let picture = shown.pictures.borrow().clone().unwrap();
            while !stop.is_cancelled() {
                let mut next = (*picture).clone();
                next.taken_at = monotonic_ms();
                shown.pictures.send_replace(Some(Arc::new(next)));
            }
        }
    });
    let source = "local all = {x = 0, y = 0, width = 960, height = 540}
        print(find('green', all))
        all.timeout = 100
        print(find('green', all))";
    let outcome = game.run(source, 5_000).await.unwrap();
    stop.cancel();
    screen.join().unwrap();
    assert!(outcome.detail.starts_with("The script ended"), "{}", outcome.detail);
}

#[tokio::test]
async fn a_click_on_a_moving_target_lands_ahead_of_where_it_was_seen() {
    let game = Game::new().await;
    // It moves 100 pixels in a second, so it stays in the window for more than three.
    let source = "local t repeat t = find('red', {timeout = 20000, moving = true}) until t.vx ~= 0
        wait(100)
        click(t)
        print(t.x, t.vx, t.seenAt)";
    let started = monotonic_ms();
    let said = tokio::select! {
        said = game.finished(source) => said,
        () = async {
            loop {
                let now = monotonic_ms();
                game.shown.show_as_of(now, &[(RED, Point2D::new(80.0 + (now - started) / 10.0, 150.0))]);
                sleep(Duration::from_millis(33)).await;
            }
        } => unreachable!(),
    };
    let ended = monotonic_ms();
    let printed: Vec<f64> = said.rsplit(' ').take(3).map(|number| number.parse().unwrap()).collect();
    let [seen_at, speed, seen] = printed[..] else { unreachable!() };
    // A square is drawn at whole pixels, which matters from one picture to the next.
    assert!((60.0..140.0).contains(&speed), "it moves {speed} pixels in a second");
    // At least the wait, and at most all the time until the end, however long a busy machine took. The first click
    // reckons with 10 ms for the pointer, which can be there sooner.
    let ahead_ms = (game.clicks()[0].x - seen) / speed * 1_000.0;
    assert!((99.0..ended - seen_at + 11.0).contains(&ahead_ms), "it clicked {ahead_ms} ms ahead");
}

#[tokio::test]
async fn a_click_ahead_stays_in_the_picture_when_the_window_does_not() {
    let game = Game::new().await;
    let partly_off = Rect2D::new(1500.0, 100.0, 800.0, 600.0);
    game.desk.desktop.send_modify(|desktop| desktop.windows[0].content = Some(partly_off));
    // It moves 100 pixels in a second, so the wait puts it past the right edge at 960. It sets off again and
    // again, so that a script that is late still sees it move.
    let source = "local t repeat t = find('red', {timeout = 20000, moving = true}) until t.vx > 80
        wait(2000)
        click(t)";
    let started = monotonic_ms();
    tokio::select! {
        _ = game.finished(source) => {}
        () = async {
            loop {
                let now = monotonic_ms();
                let x = 800.0 + ((now - started) / 10.0) % 130.0;
                game.shown.show_as_of(now, &[(RED, Point2D::new(x, 150.0))]);
                sleep(Duration::from_millis(33)).await;
            }
        } => unreachable!(),
    }
    let clicks = game.clicks();
    assert!(clicks.len() == 1 && (955.0..960.0).contains(&clicks[0].x), "{clicks:?}");
}

#[tokio::test]
async fn a_loop_without_an_end_stops_at_its_time_limit() {
    let game = Game::new().await;
    let started = Instant::now();
    let outcome = game.run("print('hits', 3) while true do end", 1_000).await.unwrap();
    assert!(outcome.succeeded, "a loop until the time is up is how a game is played");
    assert!(outcome.detail.contains("time limit") && outcome.detail.ends_with("It printed: hits 3"), "{}", outcome.detail);
    assert!(started.elapsed() < Duration::from_secs(4));
}

#[tokio::test]
async fn the_stop_key_ends_a_script_at_once_and_releases_what_it_holds() {
    for source in ["while true do end", "while true do wait(60000) end", "press('space', 5000)", "while true do color(1, 1) end"]
    {
        assert_quick(source, Duration::from_millis(200), async || {
            let game = Game::new().await;
            let (result, stopped_at) = tokio::join!(game.run(source, PLENTY_MS), async {
                after(100, || game.cancel.cancel()).await;
                Instant::now()
            });
            let took = stopped_at.elapsed();
            assert!(matches!(result, Err(DesktopError::Cancelled)), "{source}");
            assert!(game.is_released(), "{source}");
            took
        })
        .await;
    }
}

#[tokio::test]
async fn a_script_reaches_nothing_but_the_screen_and_its_own_window() {
    let game = Game::new().await;
    let source = "print(require, loadstring, load, dofile, io, os.execute, os.getenv, os.remove, package, debug, pcall, _G,
        getfenv, setfenv, collectgarbage, coroutine, newproxy)";
    let said = game.finished(source).await;
    assert!(said.ends_with(&["nil"; 17].join(" ")), "{said}");
    let detail = game.broken("\u{1b}LuaQ").await;
    assert!(!detail.is_empty());
}

#[tokio::test]
async fn a_script_cannot_fill_the_memory() {
    let game = Game::new().await;
    let detail = game.broken("local all = {} while true do all[#all + 1] = string.rep('x', 100000) .. #all end").await;
    assert!(detail.contains("memory"), "{detail}");
}

#[tokio::test]
async fn long_texts_reach_neither_the_memory_nor_the_model() {
    let game = Game::new().await;
    // Joined, these would take 16 GB.
    let source = "local all, long = {}, string.rep('x', 8000000) .. 'end'
        for i = 1, 2000 do all[i] = long end
        print(unpack(all))";
    let said = game.finished(source).await;
    assert!(said.ends_with("xend") && said.len() < 600, "{} long", said.len());
    let detail = game.broken("error(string.rep('x', 8000000))").await;
    assert!(detail.len() < 600, "{} long", detail.len());
}

#[tokio::test]
async fn an_error_tells_the_model_the_line() {
    let game = Game::new().await;
    for (source, expected) in [
        ("local a = 1\nfly(a)", "script:2: attempt to call a nil value"),
        ("wait(1)\nif", "script:2:"),
        ("wait(1)\nclick(find('green'))", "script:2: click got nil"),
        ("\nfind('greenish')", "script:2: greenish is no colour"),
        ("\nfind('green', {speed = 1})", "script:2: there is no option speed"),
        ("\n\ncolor(960, 1)", "script:3: (960, 1) is outside the picture, which is 960 x 540"),
        ("click(1 / 0, 1)", "outside the picture"),
        ("press('nokey')", "there is no key nokey"),
    ] {
        let detail = game.broken(source).await;
        assert!(detail.contains(expected), "{source}: {detail}");
    }
    assert_eq!(game.desk.sent(), []);
}

#[tokio::test]
async fn whatever_stops_a_click_stops_a_script() {
    type Event = fn(&Game);
    let events: [(Event, &str); 4] = [
        (|game| game.shown.password.store(true, Ordering::Relaxed), "a password field has the keyboard"),
        (|game| game.desk.show("2", "org.keepassxc.KeePassXC"), "Another window came to the front"),
        (|game| game.desk.show("2", "org.kde.dolphin"), "Another window came to the front"),
        (|game| game.desk.desktop.send_modify(|desktop| desktop.screens.clear()), "The screen changed"),
    ];
    for (event, reason) in events {
        assert_quick(reason, Duration::from_millis(200), async || {
            let game = Game::new().await;
            let (outcome, stopped_at) = tokio::join!(game.run("while true do click(200, 150) end", PLENTY_MS), async {
                game.first_click().await;
                event(&game);
                Instant::now()
            });
            let (took, clicks) = (stopped_at.elapsed(), game.clicks().len());
            let outcome = outcome.unwrap();
            assert!(!outcome.succeeded && outcome.safe_to_replan, "{}", outcome.detail);
            assert!(outcome.detail.contains(reason), "{}", outcome.detail);
            assert!(game.is_released());
            sleep(Duration::from_millis(150)).await;
            assert_eq!(game.clicks().len(), clicks, "{reason}: it clicked on");
            took
        })
        .await;
    }
}

#[tokio::test]
async fn a_script_does_not_start_on_another_window_than_the_model_saw() {
    let game = Game::new().await;
    game.desk.show("2", "org.kde.dolphin");
    let outcome = game.run("click(200, 150)", 1_000).await.unwrap();
    assert!(outcome.skipped_due_to_stale_frame);
    assert_eq!(game.desk.sent(), []);
}

#[tokio::test]
async fn a_script_clicks_only_in_its_window() {
    let game = Game::new().await;
    assert!(game.broken("click(600, 150)").await.contains("(600, 150) is outside the window"));
    let mut note = window("2", "org.kde.plasmashell");
    note.content = Some(Rect2D::new(380.0, 280.0, 100.0, 100.0));
    game.desk.desktop.send_modify(|desktop| desktop.windows.push(note));
    assert!(game.broken("click(200, 150)").await.contains("another window lies over (200, 150)"));
    game.finished("click(300, 250)").await;
    assert_eq!(game.clicks(), [Point2D::new(300.0, 250.0)]);
}

#[tokio::test]
async fn a_script_does_not_click_where_another_window_could_be_on_top() {
    let game = Game::new().await;
    let mut below = window("2", "org.kde.dolphin");
    below.content = Some(Rect2D::new(380.0, 280.0, 100.0, 100.0));
    game.desk.desktop.send_modify(|desktop| desktop.windows.insert(0, below));
    game.finished("click(200, 150)").await;
    game.desk.desktop.send_modify(|desktop| desktop.hides_stacking = true);
    assert!(game.broken("click(200, 150)").await.contains("another window lies over (200, 150), or could"));
    game.finished("click(300, 250)").await;
    assert_eq!(game.clicks(), [SQUARE, Point2D::new(300.0, 250.0)]);
}

#[tokio::test]
async fn a_window_that_comes_while_the_pointer_moves_gets_no_click() {
    let game = Game::on(Desk { interrupt_on_move: true, ..Desk::new() }).await;
    let outcome = game.run("click(200, 150)", 10_000).await.unwrap();
    assert!(outcome.detail.contains("Another window came to the front"), "{}", outcome.detail);
    assert_eq!(game.desk.sent(), []);
}

#[tokio::test]
async fn a_script_needs_to_know_where_its_window_is() {
    let game = Game::new().await;
    game.desk.desktop.send_modify(|desktop| desktop.windows[0].content = None);
    assert!(game.broken("click(200, 150)").await.contains("does not tell where its windows are"));
    let elsewhere = Rect2D::new(1900.0, 100.0, 800.0, 600.0);
    game.desk.desktop.send_modify(|desktop| desktop.windows[0].content = Some(elsewhere));
    assert!(game.run("click(200, 150)", 1_000).await.unwrap().detail.contains("no longer on the screen"));
    assert_eq!(game.desk.sent(), []);
}

#[tokio::test]
async fn keys_that_need_the_users_word_are_not_pressed() {
    let game = Game::new().await;
    game.finished("press('space')").await;
    assert_eq!(game.desk.sent(), [Sent::Key(' '.into(), true), Sent::Key(' '.into(), false)]);
    let quit = if cfg!(target_os = "macos") { "cmd+q" } else { "ctrl+q" };
    assert!(game.broken(&format!("press('{quit}')")).await.contains("may not press"));
    assert_eq!(game.desk.sent().len(), 2);
}

#[tokio::test]
async fn a_script_ends_after_a_thousand_inputs() {
    let game = Game::new().await;
    let outcome = game.run("while true do press('space', 0) end", 60_000).await.unwrap();
    assert!(outcome.succeeded && outcome.detail.contains("used up"), "{}", outcome.detail);
    assert_eq!(game.desk.sent().len(), 2_000);
}
