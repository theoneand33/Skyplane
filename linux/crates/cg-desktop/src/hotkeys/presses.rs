//! Desktops without a portal for shortcuts can bind a key to `skyplane-desktop press` instead, which reaches the
//! running Skyplane through [`press`].

use super::{Debounce, Hotkey};
use std::time::Instant;
use tokio::sync::mpsc::UnboundedSender;
use zbus::Connection;

const SERVICE: &str = "io.github.theoneand33.Skyplane.Shortcuts";
const PATH: &str = "/io/github/theoneand33/Skyplane/Shortcuts";

struct Presses {
    pressed: UnboundedSender<Hotkey>,
    started: Instant,
    debounce: Debounce,
}

#[zbus::interface(name = "io.github.theoneand33.Skyplane.Shortcuts")]
impl Presses {
    fn press(&mut self, id: &str) -> zbus::fdo::Result<()> {
        let key = Hotkey::from_id(id).ok_or_else(|| zbus::fdo::Error::InvalidArgs(format!("There is no shortcut {id}")))?;
        if self.debounce.accepts(key, self.started.elapsed()) {
            // The receiver is gone only while the program ends.
            let _ = self.pressed.send(key);
        }
        Ok(())
    }
}

/// Passes on what [`press`] sends, as long as `bus` lives. It is the session bus.
pub async fn receive(bus: &Connection, pressed: UnboundedSender<Hotkey>) -> zbus::Result<()> {
    let presses = Presses { pressed, started: Instant::now(), debounce: Debounce::default() };
    bus.object_server().at(PATH, presses).await?;
    bus.request_name(SERVICE).await?;
    Ok(())
}

/// Presses a shortcut of the Skyplane that runs on the session bus `bus`.
pub async fn press(bus: &Connection, key: Hotkey) -> zbus::Result<()> {
    bus.call_method(Some(SERVICE), PATH, Some(SERVICE), "Press", &(key.id(),)).await.map(drop)
}
