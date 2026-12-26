//! Players that can be controlled over D-Bus: <https://specifications.freedesktop.org/mpris-spec/latest/>.
//! Browsers are among them while a page plays something.

use super::MediaError;
use crate::paused::PausedApps;
use cg_core::desktop_control::MediaControl;
use futures_util::future::join_all;
use std::collections::HashMap;
use std::time::Duration;
use zbus::fdo::{DBusProxy, PropertiesProxy};
use zbus::{Connection, OwnedVariant};

const PREFIX: &str = "org.mpris.MediaPlayer2.";
/// Stands for whichever other player was used last.
const STAND_IN: &str = "org.mpris.MediaPlayer2.playerctld";
const PATH: &str = "/org/mpris/MediaPlayer2";
const APPLICATION: &str = "org.mpris.MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";

#[derive(Debug, PartialEq)]
enum Status {
    Playing,
    Paused,
    Stopped,
}

pub struct Player {
    name: String,
    status: Status,
    can_pause: bool,
    can_play: bool,
    can_go_next: bool,
    can_go_previous: bool,
    pid: Option<u32>,
    /// The process that this one speaks for: Plasma's browser extension tells what the browser may tell as well.
    speaks_for: Option<u32>,
    /// The name of its `.desktop` file, if it tells.
    desktop_entry: Option<String>,
}

impl Player {
    async fn read(bus: &Connection, dbus: &DBusProxy<'_>, name: String) -> Option<Self> {
        let properties = PropertiesProxy::builder(bus).destination(name.clone()).path(PATH).build().await.ok()?;
        let told = properties.get_all(PLAYER.try_into().ok()?).await.ok()?;
        let pid = dbus.get_connection_unix_process_id(name.as_str().try_into().ok()?).await.ok();
        let is = |property: &str| told.get(property).and_then(|value| bool::try_from(value).ok()).unwrap_or(false);
        let status = match told.get("PlaybackStatus").and_then(|value| <&str>::try_from(value).ok())? {
            "Playing" => Status::Playing,
            "Paused" => Status::Paused,
            _ => Status::Stopped,
        };
        let metadata = told.get("Metadata").and_then(|value| value.try_clone().ok());
        let metadata = metadata.and_then(|value| HashMap::<String, OwnedVariant>::try_from(value).ok()).unwrap_or_default();
        let speaks_for = metadata.get("kde:pid").and_then(number);
        let desktop_entry = properties.get(APPLICATION.try_into().ok()?, "DesktopEntry").await.ok();
        let desktop_entry = desktop_entry.and_then(|value| String::try_from(value).ok());
        let can = is("CanControl");
        Some(Self {
            status,
            can_pause: can && is("CanPause"),
            can_play: can && is("CanPlay"),
            can_go_next: can && is("CanGoNext"),
            can_go_previous: can && is("CanGoPrevious"),
            pid,
            speaks_for,
            desktop_entry,
            name,
        })
    }

    fn is_paused(&self, paused: &PausedApps) -> bool {
        // Several of one program are told apart by what follows: `firefox.instance_1_84`.
        let name = self.name.trim_start_matches(PREFIX);
        let program = name.split_once(".instance").map_or(name, |(program, _)| program);
        [Some(program), self.desktop_entry.as_deref()].into_iter().flatten().any(|id| paused.owner(id).is_some())
    }

    fn allows(&self, control: MediaControl) -> bool {
        match control {
            MediaControl::Pause => self.can_pause,
            MediaControl::Resume => self.can_play,
            MediaControl::Next => self.can_go_next,
            MediaControl::Previous => self.can_go_previous,
            _ => false,
        }
    }
}

fn number(value: &OwnedVariant) -> Option<u32> {
    u32::try_from(value).ok().or_else(|| i32::try_from(value).ok()?.try_into().ok())
}

/// The players that answer within `limit`. One that hangs is as good as none.
async fn players(bus: &Connection, limit: Duration, paused: &PausedApps) -> zbus::Result<Vec<Player>> {
    let dbus = DBusProxy::new(bus).await?;
    let names = dbus.list_names().await?.into_iter().map(|name| name.to_string());
    let names = names.filter(|name| name.starts_with(PREFIX) && name != STAND_IN);
    let read = names.map(async |name| tokio::time::timeout(limit, Player::read(bus, &dbus, name)).await.ok().flatten());
    let mut players: Vec<Player> = join_all(read).await.into_iter().flatten().collect();
    // The one that speaks for a paused browser goes with it.
    let kept_out: Vec<u32> = players.iter().filter(|player| player.is_paused(paused)).filter_map(|player| player.pid).collect();
    players.retain(|player| !player.is_paused(paused) && !player.speaks_for.is_some_and(|browser| kept_out.contains(&browser)));
    let spoken_for: Vec<u32> = players.iter().filter_map(|player| player.speaks_for).collect();
    players.retain(|player| player.speaks_for.is_some() || player.pid.is_none_or(|pid| !spoken_for.contains(&pid)));
    Ok(players)
}

/// The player that `control` can only be about: the one that plays, or if none does, the one that is paused.
pub async fn meant(bus: &Connection, limit: Duration, control: MediaControl, paused: &PausedApps) -> Option<String> {
    let players = players(bus, limit, paused).await.ok()?;
    let only = |status: Status| {
        let mut found = players.iter().filter(|player| player.status == status);
        found.next().filter(|_| found.next().is_none())
    };
    let plays = players.iter().any(|player| player.status == Status::Playing);
    let player = match control {
        MediaControl::Pause => only(Status::Playing),
        // Something plays already, so another one may be meant.
        MediaControl::Resume if plays => None,
        MediaControl::Resume => only(Status::Paused),
        _ if plays => only(Status::Playing),
        _ => only(Status::Paused),
    };
    player.filter(|player| player.allows(control)).map(|player| player.name.clone())
}

pub async fn control(
    bus: &Connection,
    limit: Duration,
    control: MediaControl,
    paused: &PausedApps,
) -> Result<String, MediaError> {
    let (method, done) = match control {
        MediaControl::Pause => ("Pause", "Paused"),
        MediaControl::Resume => ("Play", "Resumed"),
        MediaControl::Next => ("Next", "Skipped to the next track in"),
        _ => ("Previous", "Went to the previous track in"),
    };
    let player = meant(bus, limit, control, paused).await;
    let player = player.ok_or_else(|| MediaError::Unchanged("It is not certain which player is meant".into()))?;
    let called = bus.call_method(Some(player.as_str()), PATH, Some(PLAYER), method, &());
    let short = player.trim_start_matches(PREFIX);
    match tokio::time::timeout(limit, called).await {
        Ok(Ok(_)) => Ok(format!("{done} {short}")),
        Ok(Err(error)) => Err(MediaError::Unchanged(format!("{short} refused: {error}"))),
        Err(_) => Err(MediaError::Unclear(format!("{short} did not answer"))),
    }
}
