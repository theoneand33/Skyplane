use super::{Desktop, Pointer};
use cg_core::models::Point2D;
use tokio::sync::watch;
use zbus::Connection;
use zbus::message::Header;

const PATH: &str = "/dev/cloudglide/Desktop";

/// Receives what code inside a compositor reports over D-Bus.
struct Reports {
    /// The compositor's connection. Calls from anyone else are refused, since they could fake a window.
    compositor: String,
    desktop: watch::Sender<Desktop>,
    pointer: watch::Sender<Option<Point2D>>,
}

#[zbus::interface(name = "dev.cloudglide.Desktop")]
impl Reports {
    fn desktop(&self, report: &str, #[zbus(header)] header: Header<'_>) -> zbus::fdo::Result<()> {
        self.desktop.send_replace(self.read(report, &header)?);
        Ok(())
    }

    fn pointer(&self, report: &str, #[zbus(header)] header: Header<'_>) -> zbus::fdo::Result<()> {
        let (x, y) = self.read(report, &header)?;
        self.pointer.send_replace(Some(Point2D::new(x, y)));
        Ok(())
    }
}

impl Reports {
    fn read<T: serde::de::DeserializeOwned>(&self, report: &str, header: &Header<'_>) -> zbus::fdo::Result<T> {
        if header.sender().is_none_or(|sender| sender.as_str() != self.compositor) {
            return Err(zbus::fdo::Error::AccessDenied("Only the compositor may report".into()));
        }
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
    bus.object_server().at(PATH, Reports { compositor, desktop, pointer }).await?;
    Ok((desktops, places))
}
