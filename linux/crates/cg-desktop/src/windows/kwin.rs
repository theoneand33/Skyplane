use super::{Desktop, Window, Windows};
use async_trait::async_trait;
use cg_core::models::Point2D;
use std::io::Write;
use tokio::sync::watch;
use zbus::Connection;

const SERVICE: &str = "org.kde.KWin";
const MANAGER: &str = "org.kde.kwin.Scripting";
const REPORTS: &str = "/dev/cloudglide/Desktop";
const REPORT_SCRIPT: &str = "cloudglide-reports";

/// Watches the desktop through a script that runs inside KWin and calls back over D-Bus.
pub struct KWin {
    bus: Connection,
    desktop: watch::Receiver<Desktop>,
    pointer: watch::Receiver<Option<Point2D>>,
}

/// Receives the script's calls.
struct Reports {
    /// KWin's connection. Calls from anyone else are refused, since they could fake a window.
    kwin: String,
    desktop: watch::Sender<Desktop>,
    pointer: watch::Sender<Option<Point2D>>,
}

#[zbus::interface(name = "dev.cloudglide.Desktop")]
impl Reports {
    fn desktop(&self, report: &str, #[zbus(header)] header: zbus::message::Header<'_>) -> zbus::fdo::Result<()> {
        self.check(&header)?;
        let desktop = serde_json::from_str(report).map_err(|error| zbus::fdo::Error::InvalidArgs(error.to_string()))?;
        self.desktop.send_replace(desktop);
        Ok(())
    }

    fn pointer(&self, report: &str, #[zbus(header)] header: zbus::message::Header<'_>) -> zbus::fdo::Result<()> {
        self.check(&header)?;
        let (x, y) = serde_json::from_str(report).map_err(|error| zbus::fdo::Error::InvalidArgs(error.to_string()))?;
        self.pointer.send_replace(Some(Point2D::new(x, y)));
        Ok(())
    }
}

impl Reports {
    fn check(&self, header: &zbus::message::Header<'_>) -> zbus::fdo::Result<()> {
        let from_kwin = header.sender().is_some_and(|sender| sender.as_str() == self.kwin);
        from_kwin.then_some(()).ok_or_else(|| zbus::fdo::Error::AccessDenied("Only KWin may report".into()))
    }
}

impl KWin {
    /// `bus` is the session bus.
    pub async fn connect(bus: Connection) -> zbus::Result<Self> {
        let kwin = zbus::fdo::DBusProxy::new(&bus).await?.get_name_owner(SERVICE.try_into()?).await?;
        let (desktop_sender, desktop) = watch::channel(Desktop::default());
        let (pointer_sender, pointer) = watch::channel(None);
        let reports = Reports { kwin: kwin.to_string(), desktop: desktop_sender, pointer: pointer_sender };
        bus.object_server().at(REPORTS, reports).await?;

        let own_name = bus.unique_name().map(ToString::to_string).unwrap_or_default();
        let script = include_str!("reports.js")
            .replace("OWN_BUS_NAME", &serde_json::json!(own_name).to_string())
            .replace("OWN_PROCESS", &std::process::id().to_string());
        // A crash may have left the last script behind.
        unload(&bus, REPORT_SCRIPT).await?;
        run_script(&bus, REPORT_SCRIPT, &script).await?;
        Ok(Self { bus, desktop, pointer })
    }

    /// Removes the script from KWin.
    pub async fn disconnect(&self) {
        let _ = unload(&self.bus, REPORT_SCRIPT).await;
    }
}

#[async_trait]
impl Windows for KWin {
    fn desktop(&self) -> watch::Receiver<Desktop> {
        self.desktop.clone()
    }

    fn pointer(&self) -> watch::Receiver<Option<Point2D>> {
        self.pointer.clone()
    }

    async fn activate(&self, window: &Window) {
        let script = include_str!("activate.js").replace("WINDOW_ID", &serde_json::json!(window.id).to_string());
        // A failure shows in the desktop reports, where the window does not come to the front.
        let _ = run_once(&self.bus, "cloudglide-activate", &script).await;
    }
}

/// Gives the keyboard back to the window the user was in before Cloudglide's own. `bus` is the session
/// bus.
pub async fn return_focus(bus: &Connection) -> zbus::Result<()> {
    let script = include_str!("return-focus.js").replace("OWN_PROCESS", &std::process::id().to_string());
    run_once(bus, "cloudglide-return-focus", &script).await
}

/// Runs a script that has nothing left to do afterwards.
async fn run_once(bus: &Connection, name: &str, source: &str) -> zbus::Result<()> {
    let ran = run_script(bus, name, source).await;
    unload(bus, name).await?;
    ran
}

/// Runs `source` in KWin. KWin has read the file when `run` returns.
async fn run_script(bus: &Connection, name: &str, source: &str) -> zbus::Result<()> {
    let mut file = tempfile::Builder::new().prefix("cloudglide-").suffix(".js").tempfile()?;
    file.write_all(source.as_bytes())?;
    let path = file.path().to_string_lossy();
    let id: i32 = bus
        .call_method(Some(SERVICE), "/Scripting", Some(MANAGER), "loadScript", &(path.as_ref(), name))
        .await?
        .body()
        .deserialize()?;
    if id < 0 {
        return Err(zbus::Error::Failure(format!("KWin did not load the script {name}")));
    }
    let object = format!("/Scripting/Script{id}");
    bus.call_method(Some(SERVICE), object.as_str(), Some("org.kde.kwin.Script"), "run", &()).await?;
    Ok(())
}

async fn unload(bus: &Connection, name: &str) -> zbus::Result<()> {
    bus.call_method(Some(SERVICE), "/Scripting", Some(MANAGER), "unloadScript", &(name,)).await.map(drop)
}
