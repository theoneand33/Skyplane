//! `skyplane-desktop press`: a shortcut for desktops whose own settings bind keys to commands.

use crate::Failure;
use cg_desktop::hotkeys::{self, Hotkey};
use clap::builder::{PossibleValuesParser, TypedValueParser};

#[derive(clap::Args)]
pub struct Args {
    #[arg(value_parser = PossibleValuesParser::new(Hotkey::ALL.map(Hotkey::id)).try_map(|id| Hotkey::from_id(&id).ok_or("no such shortcut")))]
    shortcut: Hotkey,
}

pub async fn run(args: Args) -> Result<(), Failure> {
    let bus = zbus::Connection::session().await?;
    hotkeys::press(&bus, args.shortcut).await.map_err(|error| match error {
        zbus::Error::FDO(error) if matches!(*error, zbus::fdo::Error::ServiceUnknown(_)) => "Skyplane is not running.".into(),
        error => error.into(),
    })
}
