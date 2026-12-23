use crate::bus::Bus;
use cg_desktop::hotkeys::{Edge, Hotkey, Keys, press, receive, release};
use std::time::Duration;

const NOW: Duration = Duration::ZERO;

#[tokio::test]
#[ignore = "needs dbus-daemon"]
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
    // A key that is held down can repeat the command.
    press(&command, Hotkey::Stop, false, NOW).await.unwrap();
    assert!(reported.try_recv().is_err());
    release(&command, Hotkey::Voice, NOW).await.unwrap();
    assert!(matches!(reported.try_recv(), Ok((Hotkey::Voice, Edge::Released { .. }))));
}

#[tokio::test]
#[ignore = "needs dbus-daemon"]
async fn slow_commands_do_not_make_a_tap_longer() {
    let bus = Bus::start();
    let (running, command) = tokio::join!(bus.connect(), bus.connect());
    let (edges, mut reported) = tokio::sync::mpsc::unbounded_channel();
    receive(&running, Keys::new(edges)).await.unwrap();
    // The release arrives first.
    release(&command, Hotkey::Voice, Duration::from_millis(900)).await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    press(&command, Hotkey::Voice, true, Duration::from_millis(1_500)).await.unwrap();
    assert_eq!(reported.try_recv(), Ok((Hotkey::Voice, Edge::Pressed { release_follows: true })));
    let Ok((Hotkey::Voice, Edge::Released { held })) = reported.try_recv() else { panic!("it is up") };
    assert!((50..=100).contains(&held.as_millis()), "{held:?}");
}
