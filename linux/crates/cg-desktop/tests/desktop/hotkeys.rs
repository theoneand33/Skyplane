use cg_desktop::hotkeys::{Debounce, Hotkey};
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
