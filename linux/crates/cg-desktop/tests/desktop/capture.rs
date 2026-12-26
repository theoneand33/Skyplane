use crate::support::{Desk, paused, window};
use async_trait::async_trait;
use cg_core::clock::monotonic_ms;
use cg_core::controls::Controls;
use cg_core::coordinates::ImageMapping;
use cg_core::models::Rect2D;
use cg_core::ports::ScreenCapture;
use cg_desktop::accessibility::{Inspector, Outline};
use cg_desktop::capture::{Capture, Picture, Pictures, PixelOrder, RawPicture, Screen};
use cg_desktop::paused::PausedApps;
use cg_desktop::windows::{Desktop, Window, Windows};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::sync::watch;

#[derive(Default)]
struct Shared(watch::Sender<Option<Arc<Picture>>>);

impl Shared {
    fn show(&self, brightness: u8) {
        self.show_from(brightness, monotonic_ms());
    }

    fn show_from(&self, brightness: u8, taken_at: f64) {
        self.show_pixels(vec![brightness; 192 * 108 * 4], taken_at);
    }

    fn show_pixels(&self, pixels: Vec<u8>, taken_at: f64) {
        let raw = RawPicture { width: 192, height: 108, stride: 192 * 4, order: PixelOrder::Bgrx, pixels: &pixels };
        self.0.send_replace(Picture::new(raw, taken_at).map(Arc::new));
    }
}

impl Screen for Shared {
    fn pictures(&self, bounds: Rect2D) -> Option<Pictures> {
        (bounds.x == 0.0).then(|| self.0.subscribe())
    }
}

#[derive(Default)]
struct Reader {
    password: AtomicBool,
    /// Something that happens while the window is read.
    meanwhile: Option<Box<dyn Fn() + Send + Sync>>,
    /// The places of what it tells about.
    told: Option<Vec<Rect2D>>,
}

#[async_trait]
impl Inspector for Reader {
    async fn password_has_focus(&self) -> bool {
        self.password.load(Ordering::Relaxed)
    }

    async fn outline(&self, window: &Window, _: ImageMapping<'_>) -> Outline {
        if let Some(meanwhile) = &self.meanwhile {
            meanwhile();
        }
        let (text, told) = (format!("[0] frame \"{}\"", window.title), self.told.clone());
        Outline { text, told, controls: Some(Controls::default()), ..Outline::default() }
    }
}

fn capture(desk: &Arc<Desk>, reader: Reader) -> (Arc<Shared>, Arc<Reader>, Capture) {
    capture_without(PausedApps::default(), desk, reader)
}

fn capture_without(paused: PausedApps, desk: &Arc<Desk>, reader: Reader) -> (Arc<Shared>, Arc<Reader>, Capture) {
    let (shared, reader) = (Arc::new(Shared::default()), Arc::new(reader));
    let capture = Capture::new(shared.clone(), desk.clone(), desk.pointer.subscribe(), reader.clone(), desk.clone(), paused);
    (shared, reader, capture)
}

#[tokio::test(start_paused = true)]
async fn a_frame_describes_the_front_window_and_the_open_apps() {
    let desk = Arc::new(Desk::new());
    desk.desktop.send_modify(|desktop| {
        desktop.windows.insert(0, window("2", "org.kde.dolphin"));
        desktop.windows.insert(0, window("3", "org.keepassxc.KeePassXC"));
    });
    let (shared, _, capture) = capture(&desk, Reader::default());
    shared.show(80);
    let frame = capture.latest_frame().await.unwrap();
    assert_eq!((frame.frontmost_app.as_str(), frame.window_title.as_str()), ("Kate", "Window 1"));
    assert_eq!(frame.ax_summary, "[Desktop] KDE\n[Open Apps] Dolphin, Kate\n[0] frame \"Window 1\"");
    assert_eq!((frame.image_width, frame.image_height), (192, 108));
    assert_eq!(frame.jpeg[..2], [0xFF, 0xD8]);
}

#[tokio::test(start_paused = true)]
async fn a_window_is_described_if_only_empty_parts_of_it_are_not_told() {
    let desk = Arc::new(Desk::new());
    // The left half of the window has a pattern on it, as the screen next to it does. The right half is empty.
    let pattern = |at: usize| (at % 192 < 50 || at % 192 >= 90).then_some((at % 7) as u8 * 30);
    let pixels: Vec<u8> = (0..192 * 108 * 4).map(|at| pattern(at / 4).unwrap_or(200)).collect();
    let half = |x: f64| Rect2D::new(x, 100.0, 400.0, 600.0);
    for (told, expected) in
        [(None, false), (Some(vec![half(100.0)]), true), (Some(vec![half(500.0)]), false), (Some(vec![]), false)]
    {
        let (shared, _, capture) = capture(&desk, Reader { told: told.clone(), ..Reader::default() });
        shared.show_pixels(pixels.clone(), monotonic_ms());
        assert_eq!(capture.latest_frame().await.unwrap().is_described, expected, "{told:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn the_controls_are_only_known_while_nothing_lies_over_the_window() {
    let desk = Arc::new(Desk::new());
    let (shared, _, capture) = capture(&desk, Reader::default());
    shared.show(80);
    assert!(capture.fresh_frame().await.unwrap().controls.is_some());
    let mut note = window("2", "org.kde.plasmashell");
    note.content = Some(Rect2D::new(850.0, 50.0, 200.0, 100.0));
    desk.desktop.send_modify(|desktop| desktop.windows.push(note));
    assert!(capture.fresh_frame().await.unwrap().controls.is_none());
}

#[tokio::test(start_paused = true)]
async fn a_window_that_could_lie_over_the_front_one_hides_its_controls() {
    let desk = Arc::new(Desk::new());
    let (shared, _, capture) = capture(&desk, Reader::default());
    shared.show(80);
    desk.desktop.send_modify(|desktop| desktop.windows.insert(0, window("2", "org.kde.dolphin")));
    assert!(capture.fresh_frame().await.unwrap().controls.is_some(), "it lies below");
    desk.desktop.send_modify(|desktop| desktop.hides_stacking = true);
    assert!(capture.fresh_frame().await.unwrap().controls.is_none());
}

/// The windows of a compositor whose reports have ended.
struct Ended(watch::Receiver<Desktop>);

#[async_trait]
impl Windows for Ended {
    fn desktop(&self) -> watch::Receiver<Desktop> {
        self.0.clone()
    }

    async fn activate(&self, _: &Window) {}
}

#[tokio::test(start_paused = true)]
async fn nothing_is_captured_once_the_desktop_no_longer_reports_its_windows() {
    let desk = Arc::new(Desk::new());
    let (reports, desktop) = watch::channel(desk.desktop.borrow().clone());
    let (shared, windows) = (Arc::new(Shared::default()), Arc::new(Ended(desktop)));
    let reader = Arc::new(Reader::default());
    let pointer = desk.pointer.subscribe();
    let capture = Capture::new(shared.clone(), windows, pointer, reader, desk.clone(), PausedApps::default());
    shared.show(80);
    assert!(capture.latest_frame().await.is_ok());
    drop(reports);
    assert!(capture.latest_frame().await.unwrap_err().0.contains("no longer reports"));
}

#[tokio::test(start_paused = true)]
async fn password_managers_are_never_captured() {
    let desk = Arc::new(Desk::new());
    let (shared, _, capture) = capture(&desk, Reader::default());
    shared.show(80);
    desk.show("2", "org.keepassxc.KeePassXC");
    let error = capture.latest_frame().await.unwrap_err();
    assert!(error.0.starts_with("Screen capture blocked"), "{error}");
}

#[tokio::test(start_paused = true)]
async fn an_old_picture_of_a_password_manager_is_not_used_after_it_closes() {
    let desk = Arc::new(Desk::new());
    let (shared, _, capture) = capture(&desk, Reader::default());
    desk.show("2", "org.keepassxc.KeePassXC");
    assert!(capture.latest_frame().await.is_err());
    shared.show(80);
    tokio::time::advance(Duration::from_millis(2)).await;
    desk.show("1", "org.kde.kate");
    let error = capture.latest_frame().await.unwrap_err();
    assert!(error.0.contains("can show a password manager"), "{error}");
    shared.show(90);
    assert!(capture.latest_frame().await.is_ok());
}

#[tokio::test(start_paused = true)]
async fn a_paused_app_is_never_captured_and_the_list_can_change_at_any_time() {
    let (desk, list) = (Arc::new(Desk::new()), paused(&[]));
    let (shared, _, capture) = capture_without(list.subscribe().into(), &desk, Reader::default());
    shared.show(80);
    assert!(capture.latest_frame().await.is_ok());
    list.send_replace(paused(&[("org.kde.kate", "Kate")]).borrow().clone());
    let error = capture.latest_frame().await.unwrap_err();
    assert_eq!(error.0, "Kate is in front, and it is one of your paused apps");
    list.send_replace(Vec::new());
    assert!(capture.latest_frame().await.is_ok(), "the last picture will do, since a still screen sends no other");
}

#[tokio::test(start_paused = true)]
async fn a_screen_with_a_paused_app_is_not_captured_though_another_window_is_in_front() {
    let (desk, list) = (Arc::new(Desk::new()), paused(&[("com.slack.Slack", "Slack")]));
    let (shared, _, capture) = capture_without(list.subscribe().into(), &desk, Reader::default());
    let place = |content: Option<Rect2D>| {
        desk.desktop.send_modify(|desktop| {
            desktop.windows.retain(|window| window.id != "2");
            desktop.windows.insert(0, Window { content, ..window("2", "slack") });
        });
    };
    let (beside, below) = (Rect2D::new(700.0, 100.0, 400.0, 600.0), Rect2D::new(200.0, 200.0, 300.0, 300.0));
    for content in [Some(beside), Some(below), None] {
        place(content);
        shared.show(80);
        let error = capture.fresh_frame().await.unwrap_err();
        assert!(error.0.starts_with("Slack is open on this screen"), "{content:?}: {error}");
    }
    // Windows reports it all the same.
    desk.desktop.send_modify(|desktop| (desktop.windows[0].content, desktop.windows[0].is_minimized) = (None, true));
    tokio::task::yield_now().await;
    tokio::time::advance(Duration::from_millis(2)).await;
    shared.show(80);
    assert!(capture.fresh_frame().await.is_ok(), "it is minimized");
    place(Some(Rect2D::new(1920.0, 0.0, 800.0, 600.0)));
    tokio::task::yield_now().await;
    tokio::time::advance(Duration::from_millis(2)).await;
    shared.show(80);
    let frame = capture.fresh_frame().await.unwrap();
    assert!(frame.ax_summary.contains("[Open Apps] Kate\n"), "its name is left out too: {}", frame.ax_summary);
}

#[tokio::test(start_paused = true)]
async fn a_paused_app_that_comes_and_goes_during_a_capture_is_not_in_the_frame() {
    let (desk, list) = (Arc::new(Desk::new()), paused(&[("org.kde.dolphin", "Dolphin")]));
    let (shared, came) = (Arc::new(Shared::default()), AtomicBool::new(false));
    let show_once = {
        let (desk, shared) = (desk.clone(), shared.clone());
        move || {
            if !came.swap(true, Ordering::Relaxed) {
                desk.desktop.send_modify(|desktop| desktop.windows.push(window("2", "org.kde.dolphin")));
                shared.show(200);
            }
        }
    };
    let reader = Arc::new(Reader { meanwhile: Some(Box::new(show_once)), ..Reader::default() });
    let pointer = desk.pointer.subscribe();
    let capture = Capture::new(shared.clone(), desk.clone(), pointer, reader, desk.clone(), list.subscribe().into());
    shared.show(80);
    assert!(capture.fresh_frame().await.unwrap_err().0.contains("Dolphin"));
}

#[tokio::test(start_paused = true)]
async fn an_old_picture_of_a_paused_app_is_not_used_after_it_has_gone() {
    let (desk, list) = (Arc::new(Desk::new()), paused(&[("org.kde.dolphin", "Dolphin")]));
    let (shared, _, capture) = capture_without(list.subscribe().into(), &desk, Reader::default());
    let beside = Window { content: Some(Rect2D::new(950.0, 100.0, 400.0, 600.0)), ..window("2", "org.kde.dolphin") };
    desk.desktop.send_modify(|desktop| desktop.windows.push(beside));
    assert!(capture.latest_frame().await.is_err());
    shared.show(80);
    tokio::time::advance(Duration::from_millis(2)).await;
    // The window in front stays the same.
    desk.desktop.send_modify(|desktop| desktop.windows.retain(|window| window.id != "2"));
    assert!(capture.latest_frame().await.unwrap_err().0.contains("or a paused app"));
    shared.show(90);
    assert!(capture.latest_frame().await.is_ok());
}

#[tokio::test(start_paused = true)]
async fn nothing_is_captured_while_a_password_is_typed() {
    let desk = Arc::new(Desk::new());
    let (shared, reader, capture) = capture(&desk, Reader::default());
    shared.show(80);
    reader.password.store(true, Ordering::Relaxed);
    assert!(capture.fresh_frame().await.unwrap_err().0.contains("password field"));
}

#[tokio::test(start_paused = true)]
async fn a_frame_is_reused_until_the_screen_or_the_window_changes() {
    let desk = Arc::new(Desk::new());
    let (shared, _, capture) = capture(&desk, Reader::default());
    shared.show(80);
    let first = capture.latest_frame().await.unwrap().sequence;
    assert_eq!(capture.latest_frame().await.unwrap().sequence, first);
    shared.show(90);
    assert_eq!(capture.latest_frame().await.unwrap().sequence, first + 1);
    desk.show("2", "org.kde.dolphin");
    let frame = capture.latest_frame().await.unwrap();
    assert_eq!((frame.sequence, frame.frontmost_app.as_str()), (first + 2, "Dolphin"));
}

#[tokio::test(start_paused = true)]
async fn a_screen_without_changes_still_gives_a_fresh_frame() {
    let desk = Arc::new(Desk::new());
    let (shared, _, capture) = capture(&desk, Reader::default());
    shared.show(80);
    let first = capture.fresh_frame().await.unwrap();
    let second = capture.fresh_frame().await.unwrap();
    assert_eq!(second.sequence, first.sequence + 1);
    assert_eq!(second.perceptual_hash, first.perceptual_hash);
}

#[tokio::test(start_paused = true)]
async fn the_first_picture_may_come_late_and_be_older_than_the_question() {
    let desk = Arc::new(Desk::new());
    let (shared, _, capture) = capture(&desk, Reader::default());
    assert!(capture.fresh_frame().await.unwrap_err().0.contains("no picture"));
    let taken_at = monotonic_ms();
    tokio::time::advance(Duration::from_millis(2)).await;
    let (frame, ()) = tokio::join!(capture.fresh_frame(), async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        shared.show_from(80, taken_at);
    });
    assert_eq!(frame.unwrap().image_width, 192, "a still screen sends no other");
}

#[tokio::test(start_paused = true)]
async fn a_frame_never_mixes_two_windows() {
    let desk = Arc::new(Desk::new());
    let switched = AtomicBool::new(false);
    let meanwhile = {
        let desk = desk.clone();
        move || {
            if !switched.swap(true, Ordering::Relaxed) {
                desk.show("2", "org.kde.dolphin");
            }
        }
    };
    let (shared, _, capture) = capture(&desk, Reader { meanwhile: Some(Box::new(meanwhile)), ..Reader::default() });
    shared.show(80);
    let frame = capture.latest_frame().await.unwrap();
    assert_eq!(frame.frontmost_app, "Dolphin");
    assert!(frame.ax_summary.ends_with("\"Window 2\""));
}

#[tokio::test(start_paused = true)]
async fn the_end_of_sharing_is_reported() {
    let desk = Arc::new(Desk::new());
    struct Ended;
    impl Screen for Ended {
        fn pictures(&self, _: Rect2D) -> Option<Pictures> {
            Some(watch::channel(None).1)
        }
    }
    let reader = Arc::new(Reader::default());
    let pointer = desk.pointer.subscribe();
    let capture = Capture::new(Arc::new(Ended), desk.clone(), pointer, reader, desk.clone(), PausedApps::default());
    assert_eq!(capture.latest_frame().await.unwrap_err().0, "Screen sharing has ended.");
}
