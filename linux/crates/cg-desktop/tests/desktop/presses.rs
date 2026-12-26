use crate::bus::Bus;
use cg_desktop::hotkeys::{Edge, Hotkey, Keys, press, receive, release};
use std::time::Duration;
use tokio::time::Instant;

const NOW: Duration = Duration::ZERO;

#[tokio::test]
async fn commands_press_and_release_the_shortcuts_of_the_running_skyplane() {
    let bus = Bus::start();
    let (running, command) = tokio::join!(bus.connect(), bus.connect());
    assert!(press(&command, Hotkey::Stop, false, NOW).await.is_err(), "nobody is there yet");

    let (edges, mut reported) = tokio::sync::mpsc::unbounded_channel();
    receive(&running, Keys::new(edges)).await.unwrap();
    for (key, holds) in [(Hotkey::Voice, true), (Hotkey::Composer, false), (Hotkey::Stop, false)] {
        press(&command, key, holds, NOW).await.unwrap();
        assert_eq!(reported.try_recv(), Ok((key, Edge::Pressed { release_follows: holds })));
    }
    // A key that is held down can repeat the command. The age keeps it close to the first, however late it arrives.
    press(&command, Hotkey::Stop, false, Duration::from_secs(10)).await.unwrap();
    assert!(reported.try_recv().is_err());
    release(&command, Hotkey::Voice, NOW).await.unwrap();
    assert!(matches!(reported.try_recv(), Ok((Hotkey::Voice, Edge::Released { .. }))));
}

#[tokio::test]
async fn slow_commands_do_not_make_a_tap_longer() {
    let bus = Bus::start();
    let (running, command) = tokio::join!(bus.connect(), bus.connect());
    let (edges, mut reported) = tokio::sync::mpsc::unbounded_channel();
    receive(&running, Keys::new(edges)).await.unwrap();
    // The release arrives first.
    let (down, up) = (Duration::from_secs(30), Duration::from_millis(900));
    let before_release = Instant::now();
    release(&command, Hotkey::Voice, up).await.unwrap();
    let after_release = Instant::now();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let before_press = Instant::now();
    press(&command, Hotkey::Voice, true, down).await.unwrap();
    let after_press = Instant::now();
    assert_eq!(reported.try_recv(), Ok((Hotkey::Voice, Edge::Pressed { release_follows: true })));
    let Ok((Hotkey::Voice, Edge::Released { held })) = reported.try_recv() else { panic!("it is up") };
    // The time between the two arrivals does not count as holding.
    let (shortest, longest) = (down - up - (after_press - before_release), down - up - (before_press - after_release));
    assert!((shortest..=longest).contains(&held), "{held:?} is not in {shortest:?}..={longest:?}");
}
