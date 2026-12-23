use cg_desktop::hotkeys::{Edge, Hotkey, Keys};
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::time::Instant;

const PRESSED: Edge = Edge::Pressed { release_follows: true };
const PRESSED_ONLY: Edge = Edge::Pressed { release_follows: false };

fn released(ms: u64) -> Edge {
    Edge::Released { held: Duration::from_millis(ms) }
}

fn keys() -> (Keys, UnboundedReceiver<(Hotkey, Edge)>) {
    let (edges, reported) = unbounded_channel();
    (Keys::new(edges), reported)
}

async fn after(ms: u64) {
    tokio::time::advance(Duration::from_millis(ms)).await;
}

fn voice(reported: &mut UnboundedReceiver<(Hotkey, Edge)>) -> Vec<Edge> {
    std::iter::from_fn(|| reported.try_recv().ok()).map(|(key, edge)| (key == Hotkey::Voice).then_some(edge).unwrap()).collect()
}

#[tokio::test(start_paused = true)]
async fn a_bounce_counts_once_per_shortcut() {
    let (mut keys, mut reported) = keys();
    keys.press(Hotkey::Voice, false, Instant::now());
    after(100).await;
    keys.press(Hotkey::Voice, false, Instant::now());
    keys.press(Hotkey::Stop, false, Instant::now());
    after(100).await;
    keys.press(Hotkey::Voice, false, Instant::now());
    let pressed: Vec<_> = std::iter::from_fn(|| reported.try_recv().ok()).collect();
    assert_eq!(pressed, [Hotkey::Voice, Hotkey::Stop, Hotkey::Voice].map(|key| (key, PRESSED_ONLY)));
}

#[tokio::test(start_paused = true)]
async fn a_held_key_that_repeats_is_pressed_once() {
    let (mut keys, mut reported) = keys();
    keys.press(Hotkey::Voice, true, Instant::now());
    after(600).await;
    for _ in 0..100 {
        keys.press(Hotkey::Voice, true, Instant::now());
        after(40).await;
    }
    keys.release(Hotkey::Voice, Instant::now());
    after(300).await;
    keys.press(Hotkey::Voice, true, Instant::now());
    assert_eq!(voice(&mut reported), [PRESSED, released(4_600), PRESSED]);
}

#[tokio::test(start_paused = true)]
async fn after_a_lost_release_the_next_press_counts() {
    let (mut keys, mut reported) = keys();
    keys.press(Hotkey::Voice, true, Instant::now());
    after(2_000).await;
    keys.press(Hotkey::Voice, true, Instant::now());
    assert_eq!(voice(&mut reported), [PRESSED, PRESSED_ONLY]);
    // The desktop does report them after all.
    keys.release(Hotkey::Voice, Instant::now());
    after(300).await;
    keys.press(Hotkey::Voice, true, Instant::now());
    assert_eq!(voice(&mut reported), [released(0), PRESSED]);
}

#[tokio::test(start_paused = true)]
async fn a_release_shows_that_the_next_one_will_come_too() {
    let (mut keys, mut reported) = keys();
    for _ in 0..2 {
        keys.press(Hotkey::Voice, false, Instant::now());
        after(1_000).await;
        keys.release(Hotkey::Voice, Instant::now());
        after(1_000).await;
    }
    assert_eq!(voice(&mut reported), [PRESSED_ONLY, released(1_000), PRESSED, released(1_000)]);
}

#[tokio::test(start_paused = true)]
async fn a_release_that_overtakes_its_press_ends_it() {
    let (mut keys, mut reported) = keys();
    let pressed = Instant::now();
    after(80).await;
    keys.release(Hotkey::Voice, Instant::now());
    after(30).await;
    keys.press(Hotkey::Voice, true, pressed);
    assert_eq!(voice(&mut reported), [PRESSED, released(80)]);
}

#[tokio::test(start_paused = true)]
async fn a_release_without_a_press_does_not_end_a_later_one() {
    let (mut keys, mut reported) = keys();
    keys.release(Hotkey::Voice, Instant::now());
    after(30).await;
    keys.press(Hotkey::Voice, true, Instant::now());
    assert_eq!(voice(&mut reported), [PRESSED]);
}

#[tokio::test(start_paused = true)]
async fn the_release_of_a_bounce_does_not_end_the_next_hold() {
    let (mut keys, mut reported) = keys();
    for pause in [60, 60, 200] {
        keys.press(Hotkey::Voice, true, Instant::now());
        after(10).await;
        keys.release(Hotkey::Voice, Instant::now());
        after(pause).await;
    }
    assert_eq!(voice(&mut reported), [PRESSED, released(10)]);
    keys.press(Hotkey::Voice, true, Instant::now());
    assert_eq!(voice(&mut reported), [PRESSED]);
}
