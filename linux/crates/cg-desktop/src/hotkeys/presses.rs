//! Desktops without a portal for shortcuts can bind a key to `skyplane-desktop press` and
//! `skyplane-desktop release` instead, which reach the running Skyplane through [`press`] and [`release`].

use super::{Hotkey, Keys};
use std::time::Duration;
use tokio::time::Instant;
use zbus::Connection;

const SERVICE: &str = "io.github.theoneand33.Skyplane.Shortcuts";
const PATH: &str = "/io/github/theoneand33/Skyplane/Shortcuts";

struct Presses(Keys);

/// `age_ms` is how long ago the key moved. A command takes a while to start, and one can overtake another.
#[zbus::interface(name = "io.github.theoneand33.Skyplane.Shortcuts")]
impl Presses {
    fn press(&mut self, id: &str, release_follows: bool, age_ms: u64) -> zbus::fdo::Result<()> {
        self.0.press(find(id)?, release_follows, ago(age_ms));
        Ok(())
    }

    fn release(&mut self, id: &str, age_ms: u64) -> zbus::fdo::Result<()> {
        self.0.release(find(id)?, ago(age_ms));
        Ok(())
    }
}

fn find(id: &str) -> zbus::fdo::Result<Hotkey> {
    Hotkey::from_id(id).ok_or_else(|| zbus::fdo::Error::InvalidArgs(format!("There is no shortcut {id}")))
}

fn ago(ms: u64) -> Instant {
    let now = Instant::now();
    now.checked_sub(Duration::from_millis(ms)).unwrap_or(now)
}

/// Passes on what [`press`] and [`release`] send, as long as `bus` lives. It is the session bus.
pub async fn receive(bus: &Connection, keys: Keys) -> zbus::Result<()> {
    bus.object_server().at(PATH, Presses(keys)).await?;
    bus.request_name(SERVICE).await?;
    Ok(())
}

/// Presses a shortcut of the Skyplane that runs on the session bus `bus`. The key went down `age` ago.
/// `release_follows` promises that [`release`] is called when it goes up.
pub async fn press(bus: &Connection, key: Hotkey, release_follows: bool, age: Duration) -> zbus::Result<()> {
    call(bus, "Press", &(key.id(), release_follows, age.as_millis() as u64)).await
}

/// The key went up `age` ago.
pub async fn release(bus: &Connection, key: Hotkey, age: Duration) -> zbus::Result<()> {
    call(bus, "Release", &(key.id(), age.as_millis() as u64)).await
}

async fn call<B>(bus: &Connection, method: &str, body: &B) -> zbus::Result<()>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
{
    bus.call_method(Some(SERVICE), PATH, Some(SERVICE), method, body).await.map(drop)
}
