use super::reports::receive;
use super::{Desktop, Pointer, Window, Windows};
use async_trait::async_trait;
use cg_core::desktop_control::WindowChange;
use std::io::Write;
use tokio::sync::watch;
use zbus::Connection;

pub const SERVICE: &str = "org.kde.KWin";
const MANAGER: &str = "org.kde.kwin.Scripting";
const REPORT_SCRIPT: &str = "skyplane-desktop-reports";

/// Watches the desktop through a script that runs inside KWin and calls back over D-Bus.
pub struct KWin {
    bus: Connection,
    desktop: watch::Receiver<Desktop>,
    pointer: Pointer,
}

impl KWin {
    /// `bus` is the session bus.
    pub async fn connect(bus: Connection) -> zbus::Result<Self> {
        let (desktop, pointer) = receive(&bus, SERVICE).await?;
        let own_name = bus.unique_name().map(ToString::to_string).unwrap_or_default();
        let script = include_str!("kwin/reports.js")
            .replace("OWN_BUS_NAME", &serde_json::json!(own_name).to_string())
            .replace("OWN_PROCESS", &std::process::id().to_string());
        // A crash may have left the last script behind.
        unload(&bus, REPORT_SCRIPT).await?;
        run_script(&bus, REPORT_SCRIPT, &script).await?;
        Ok(Self { bus, desktop, pointer })
    }

    pub fn pointer(&self) -> Pointer {
        self.pointer.clone()
    }
}

#[async_trait]
impl Windows for KWin {
    fn desktop(&self) -> watch::Receiver<Desktop> {
        self.desktop.clone()
    }

    async fn activate(&self, window: &Window) {
        let script = include_str!("kwin/activate.js").replace("WINDOW_ID", &serde_json::json!(window.id).to_string());
        // A failure shows in the desktop reports, where the window does not come to the front.
        let _ = run_once(&self.bus, "skyplane-desktop-activate", &script).await;
    }

    fn can(&self, _: WindowChange) -> bool {
        true
    }

    async fn change(&self, window: &Window, change: WindowChange) {
        let change = match change {
            WindowChange::Maximize => "maximize",
            WindowChange::Restore => "restore",
            WindowChange::Minimize => "minimize",
            WindowChange::Close => "close",
        };
        let script = include_str!("kwin/change.js")
            .replace("WINDOW_ID", &serde_json::json!(window.id).to_string())
            .replace("CHANGE", &serde_json::json!(change).to_string());
        // A failure shows in the desktop reports, where the window stays as it was.
        let _ = run_once(&self.bus, "skyplane-desktop-change", &script).await;
    }

    /// Plasma's desktop and its panels.
    fn is_backdrop(&self, window: &Window) -> bool {
        ["org.kde.plasmashell", "plasmashell"].contains(&window.app_id.as_str())
    }

    async fn disconnect(&self) {
        let _ = unload(&self.bus, REPORT_SCRIPT).await;
    }
}

/// Gives the keyboard back to the window the user was in before Skyplane's own. `bus` is the session
/// bus.
pub async fn return_focus(bus: &Connection) -> zbus::Result<()> {
    let script = include_str!("kwin/return-focus.js").replace("OWN_PROCESS", &std::process::id().to_string());
    run_once(bus, "skyplane-desktop-return-focus", &script).await
}

/// Runs a script that has nothing left to do afterwards.
async fn run_once(bus: &Connection, name: &str, source: &str) -> zbus::Result<()> {
    let ran = run_script(bus, name, source).await;
    unload(bus, name).await?;
    ran
}

/// Runs `source` in KWin. KWin has read the file when `run` returns.
async fn run_script(bus: &Connection, name: &str, source: &str) -> zbus::Result<()> {
    let mut file = tempfile::Builder::new().prefix("skyplane-desktop-").suffix(".js").tempfile()?;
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
