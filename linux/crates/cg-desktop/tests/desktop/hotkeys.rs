use crate::bus::Bus;
use cg_desktop::hotkeys::{Debounce, Hotkey, press, receive};
use std::time::Duration;

#[test]
fn a_bounce_counts_once_per_shortcut() {
    let mut debounce = Debounce::default();
    let mut press = |key, at| debounce.accepts(key, Duration::from_millis(at));
    assert!(press(Hotkey::Voice, 1000));
    assert!(!press(Hotkey::Voice, 1100));
    assert!(press(Hotkey::Stop, 1100), "another shortcut is not a bounce");
    assert!(press(Hotkey::Voice, 1200));
}

#[tokio::test]
#[ignore = "needs dbus-daemon"]
async fn a_command_presses_the_shortcuts_of_the_running_cloudglide() {
    let bus = Bus::start();
    let (running, command) = tokio::join!(bus.connect(), bus.connect());
    assert!(press(&command, Hotkey::Stop).await.is_err(), "nobody is there yet");

    let (pressed, mut presses) = tokio::sync::mpsc::unbounded_channel();
    receive(&running, pressed).await.unwrap();
    for key in Hotkey::ALL {
        press(&command, key).await.unwrap();
        assert_eq!(presses.try_recv(), Ok(key));
    }
    // A key that is held down can repeat the command.
    press(&command, Hotkey::Stop).await.unwrap();
    assert!(presses.try_recv().is_err());
}
