use crate::bus::Bus;
use cg_desktop::hotkeys::{Hotkey, press, receive};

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
