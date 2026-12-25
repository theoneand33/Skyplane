use super::{Desktop, Pointer, PointerPosition};
use cg_core::models::Point2D;
use tokio::sync::watch;
use zbus::Connection;
use zbus::message::Header;

const PATH: &str = "/io/github/theoneand33/Skyplane/Desktop";

/// Receives what code inside a compositor reports over D-Bus.
struct Reports {
    /// The compositor's connection. Calls from anyone else are refused, since they could fake a window.
    compositor: String,
    /// `None` once the compositor has said that no more reports come, which closes the channels.
    senders: Option<(watch::Sender<Desktop>, watch::Sender<Option<PointerPosition>>)>,
}

#[zbus::interface(name = "io.github.theoneand33.Skyplane.Desktop")]
impl Reports {
    fn desktop(&self, report: &str, #[zbus(header)] header: Header<'_>) -> zbus::fdo::Result<()> {
        let report = self.read(report, &header)?;
        if let Some((desktop, _)) = &self.senders {
            desktop.send_replace(report);
        }
        Ok(())
    }

    fn pointer(&self, report: &str, #[zbus(header)] header: Header<'_>) -> zbus::fdo::Result<()> {
        let (x, y) = self.read(report, &header)?;
        if let Some((_, pointer)) = &self.senders {
            pointer.send_replace(Some(Point2D::new(x, y).into()));
        }
        Ok(())
    }

    fn ended(&mut self, #[zbus(header)] header: Header<'_>) -> zbus::fdo::Result<()> {
        self.check(&header)?;
        self.senders = None;
        Ok(())
    }
}

impl Reports {
    fn check(&self, header: &Header<'_>) -> zbus::fdo::Result<()> {
        if header.sender().is_none_or(|sender| sender.as_str() != self.compositor) {
            return Err(zbus::fdo::Error::AccessDenied("Only the compositor may report".into()));
        }
        Ok(())
    }

    fn read<T: serde::de::DeserializeOwned>(&self, report: &str, header: &Header<'_>) -> zbus::fdo::Result<T> {
        self.check(header)?;
        serde_json::from_str(report).map_err(|error| zbus::fdo::Error::InvalidArgs(error.to_string()))
    }
}

/// Accepts reports from the program that has the name `service`.
pub async fn receive(bus: &Connection, service: &str) -> zbus::Result<(watch::Receiver<Desktop>, Pointer)> {
    let compositor = zbus::fdo::DBusProxy::new(bus).await?.get_name_owner(service.try_into()?).await?.to_string();
    let (desktop, desktops) = watch::channel(Desktop::default());
    let (pointer, places) = watch::channel(None);
    // One that an earlier attempt left may belong to a compositor that has restarted since. Mostly there
    // is none, which is an error here.
    let _ = bus.object_server().remove::<Reports, _>(PATH).await;
    bus.object_server().at(PATH, Reports { compositor, senders: Some((desktop, pointer)) }).await?;
    Ok((desktops, places))
}
