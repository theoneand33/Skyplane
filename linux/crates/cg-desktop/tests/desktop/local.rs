use crate::support::window;
use cg_core::models::{Point2D, Rect2D};
use cg_desktop::local::{dialog_closed, placed};
use cg_desktop::portal::Stream;
use cg_desktop::windows::{Desktop, Screen};
use std::time::Duration;
use tokio::sync::watch;
use tokio::time::{Instant, sleep};

const LEFT: Rect2D = Rect2D { x: 0.0, y: 0.0, width: 1920.0, height: 1080.0 };
const RIGHT: Rect2D = Rect2D { x: 1920.0, y: 0.0, width: 1280.0, height: 720.0 };

fn screen(bounds: Rect2D) -> Screen {
    Screen { bounds, scale: 1.0, name: None }
}

fn place(screens: Vec<Screen>, stream: Stream) -> Option<Vec<Rect2D>> {
    let shared = placed(&[stream], &Desktop { screens, ..Desktop::default() })?;
    Some(shared.iter().map(|screen| screen.bounds).collect())
}

fn places(screens: &[Rect2D], position: Option<(f64, f64)>, size: Option<(f64, f64)>) -> Option<Vec<Rect2D>> {
    let stream = Stream { node: 1, position: position.map(|(x, y)| Point2D::new(x, y)), size, name: None };
    place(screens.iter().copied().map(screen).collect(), stream)
}

#[test]
fn a_stream_shows_the_screen_that_the_portal_names() {
    let size = Some((1280.0, 720.0));
    assert_eq!(places(&[LEFT, RIGHT], Some((1920.0, 0.0)), size), Some(vec![RIGHT]));
    assert_eq!(places(&[LEFT, RIGHT], Some((1920.0, 0.0)), None), Some(vec![RIGHT]));
}

#[test]
fn a_stream_without_a_place_shows_the_only_screen_that_fits() {
    // Some portals give the size in pixels, which says nothing with one screen.
    assert_eq!(places(&[LEFT], None, Some((3840.0, 2160.0))), Some(vec![LEFT]));
    assert_eq!(places(&[LEFT, RIGHT], None, Some((1280.0, 720.0))), Some(vec![RIGHT]));
}

#[test]
fn a_doubt_about_the_screen_is_not_a_guess() {
    assert_eq!(places(&[LEFT, RIGHT], None, None), None);
    let twin = Rect2D { x: 1920.0, ..LEFT };
    assert_eq!(places(&[LEFT, twin], None, Some((1920.0, 1080.0))), None);
}

#[test]
fn hyprland_names_the_screen_and_its_place_is_not_believed() {
    let twin = Rect2D { x: 1920.0, ..LEFT };
    let named = |bounds: Rect2D, name: &str| Screen { name: Some(name.into()), ..screen(bounds) };
    // Every screen that its portal shares is at the origin.
    let shared = |name: Option<&str>| Stream {
        node: 1,
        position: Some(Point2D::new(0.0, 0.0)),
        size: Some((1920.0, 1080.0)),
        name: name.map(str::to_owned),
    };
    let twins = || vec![named(LEFT, "DP-1"), named(twin, "DP-2")];
    assert_eq!(place(twins(), shared(Some("DP-2"))), Some(vec![twin]));
    assert_eq!(place(twins(), shared(None)), None, "an older one does not name it");
    assert_eq!(place(vec![named(twin, "DP-2")], shared(None)), Some(vec![twin]));
    assert_eq!(place(vec![named(RIGHT, "DP-1"), named(twin, "DP-2")], shared(None)), Some(vec![twin]));
}

#[test]
fn a_size_in_pixels_fits_a_scaled_and_turned_screen() {
    let turned = Screen { scale: 1.5, ..screen(Rect2D::new(1920.0, 0.0, 720.0, 1280.0)) };
    let stream = Stream { node: 1, position: None, size: Some((1920.0, 1080.0)), name: None };
    assert_eq!(place(vec![screen(RIGHT), turned.clone()], stream), Some(vec![turned.bounds]));
}

fn with_front(app_id: &str) -> Desktop {
    Desktop { screens: vec![screen(LEFT)], windows: vec![window("1", app_id)], front: Some("1".into()), ..Desktop::default() }
}

#[tokio::test(start_paused = true)]
async fn sharing_starts_when_the_dialog_that_allowed_it_is_gone() {
    let (sender, mut desktop) = watch::channel(with_front("org.freedesktop.impl.portal.desktop.gnome"));
    let start = Instant::now();
    tokio::spawn(async move {
        sleep(Duration::from_millis(300)).await;
        let _ = sender.send(with_front("org.mozilla.firefox"));
        std::future::pending::<()>().await;
    });
    dialog_closed(&mut desktop).await;
    assert_eq!(start.elapsed(), Duration::from_millis(300));
}

#[tokio::test(start_paused = true)]
async fn a_prompt_that_stays_does_not_hold_up_sharing_for_ever() {
    let (_sender, mut desktop) = watch::channel(with_front("org.kde.kwalletd6"));
    let start = Instant::now();
    dialog_closed(&mut desktop).await;
    assert!(start.elapsed() <= Duration::from_secs(3));
}
