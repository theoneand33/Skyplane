//! `skyplane-desktop press` and `skyplane-desktop release`: shortcuts for desktops whose own settings bind keys
//! to commands.

use crate::Failure;
use cg_desktop::hotkeys::{self, Hotkey};
use clap::builder::{PossibleValuesParser, TypedValueParser};
use std::time::Duration;

#[derive(clap::Args)]
pub struct Press {
    #[command(flatten)]
    key: Key,
    /// The key also runs `release` when it goes up, so that it can be held.
    #[arg(long)]
    hold: bool,
}

#[derive(clap::Args)]
pub struct Key {
    #[arg(value_parser = PossibleValuesParser::new(Hotkey::ALL.map(Hotkey::id)).try_map(|id| Hotkey::from_id(&id).ok_or("no such shortcut")))]
    shortcut: Hotkey,
}

pub async fn press(args: Press) -> Result<(), Failure> {
    let bus = zbus::Connection::session().await?;
    explain(hotkeys::press(&bus, args.key.shortcut, args.hold, age()).await)
}

pub async fn release(key: Key) -> Result<(), Failure> {
    let bus = zbus::Connection::session().await?;
    explain(hotkeys::release(&bus, key.shortcut, age()).await)
}

/// How long ago the desktop started this command, which is when the key moved. Loading the program can take
/// longer than a tap.
fn age() -> Duration {
    /// In which Linux tells programs about time, on every machine.
    const TICKS_PER_SECOND: f64 = 100.0;
    let read = || {
        let process = std::fs::read_to_string("/proc/self/stat").ok()?;
        // The name before it, in brackets, can hold anything.
        let started: f64 = process.rsplit_once(')')?.1.split_whitespace().nth(19)?.parse().ok()?;
        let uptime: f64 = std::fs::read_to_string("/proc/uptime").ok()?.split_whitespace().next()?.parse().ok()?;
        Duration::try_from_secs_f64(uptime - started / TICKS_PER_SECOND).ok()
    };
    read().unwrap_or_default()
}

#[test]
fn the_age_of_a_command_counts_from_its_start() {
    let before = age();
    std::thread::sleep(Duration::from_millis(100));
    let passed = age() - before;
    assert!((Duration::from_millis(80)..Duration::from_secs(5)).contains(&passed), "{passed:?}");
    assert!(before < Duration::from_secs(600), "{before:?}");
}

fn explain(sent: zbus::Result<()>) -> Result<(), Failure> {
    sent.map_err(|error| match error {
        zbus::Error::FDO(error) if matches!(*error, zbus::fdo::Error::ServiceUnknown(_)) => "Skyplane is not running.".into(),
        error => error.into(),
    })
}
