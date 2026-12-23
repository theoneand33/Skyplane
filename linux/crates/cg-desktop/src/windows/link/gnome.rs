use super::reports::receive;
use super::{Desktop, LinkError, Pointer, Window, Windows};
use async_trait::async_trait;
use std::env::var_os;
use std::io::{Error, ErrorKind};
use std::path::PathBuf;
use tokio::process::Command;
use tokio::sync::watch;
use zbus::Connection;

pub const SERVICE: &str = "org.gnome.Shell";
const PATH: &str = "/io/github/theoneand33/Skyplane/Shell";
const INTERFACE: &str = "io.github.theoneand33.Skyplane.Shell";
const EXTENSION: &str = "skyplane@theoneand33.github.io";
const FILES: [(&str, &str); 2] =
    [("metadata.json", include_str!("gnome/metadata.json")), ("extension.js", include_str!("gnome/extension.js"))];

pub const NEEDS_EXTENSION: &str = "GNOME tells only its extensions which windows are open, so Skyplane has added one. \
     Log out and in once, then try again. The extension \u{201c}Skyplane\u{201d} must stay on.";

/// Watches the desktop through an extension that runs inside GNOME Shell and calls back over D-Bus.
pub struct Gnome {
    bus: Connection,
    desktop: watch::Receiver<Desktop>,
    pointer: Pointer,
}

impl Gnome {
    /// `bus` is the session bus. Without the extension it is installed, and the shell finds it when the
    /// user logs in the next time.
    pub async fn connect(bus: Connection) -> Result<Self, LinkError> {
        // Also brings an old copy up to date.
        install_extension().await?;
        let (desktop, pointer) = receive(&bus, SERVICE).await?;
        match call(&bus, "Follow", &(std::process::id(),)).await {
            Ok(()) => Ok(Self { bus, desktop, pointer }),
            Err(zbus::Error::MethodError(..) | zbus::Error::FDO(_)) => Err(LinkError::NeedsExtension),
            Err(error) => Err(error.into()),
        }
    }

    pub fn pointer(&self) -> Pointer {
        self.pointer.clone()
    }
}

#[async_trait]
impl Windows for Gnome {
    fn desktop(&self) -> watch::Receiver<Desktop> {
        self.desktop.clone()
    }

    async fn activate(&self, window: &Window) {
        // A failure shows in the desktop reports, where the window does not come to the front.
        let _ = call(&self.bus, "Activate", &(&window.id,)).await;
    }

    async fn disconnect(&self) {
        let _ = call(&self.bus, "Unfollow", &()).await;
    }
}

async fn call<B>(bus: &Connection, method: &str, body: &B) -> zbus::Result<()>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
{
    bus.call_method(Some(SERVICE), PATH, Some(INTERFACE), method, body).await.map(drop)
}

/// Turns the extension on and writes it into the user's own folder.
async fn install_extension() -> Result<(), Error> {
    let home = || var_os("HOME").map(|home| PathBuf::from(home).join(".local/share"));
    let data = var_os("XDG_DATA_HOME").filter(|path| !path.is_empty()).map(PathBuf::from).or_else(home);
    let data = data.ok_or_else(|| Error::new(ErrorKind::NotFound, "there is no home folder"))?;
    let folder = data.join("gnome-shell/extensions").join(EXTENSION);
    // Later the user may have turned it off, which stays so. It comes before the files, so that a failure
    // is not taken for that at the next try.
    if FILES.iter().any(|(name, _)| !folder.join(name).exists()) {
        enable_extension().await?;
    }
    for (name, text) in FILES {
        let file = folder.join(name);
        if std::fs::read_to_string(&file).is_ok_and(|now| now == text) {
            continue;
        }
        std::fs::create_dir_all(&folder)?;
        std::fs::write(file, text)?;
    }
    Ok(())
}

/// The shell itself can only turn on what it has found at the start of the session.
async fn enable_extension() -> Result<(), Error> {
    let gsettings = async |words: &[&str]| {
        let output = Command::new("gsettings").args(words).output().await?;
        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
        } else {
            Err(Error::other(String::from_utf8_lossy(&output.stderr).trim().to_owned()))
        }
    };
    let enabled = gsettings(&["get", "org.gnome.shell", "enabled-extensions"]).await?;
    if let Some(list) = with_extension(&enabled) {
        gsettings(&["set", "org.gnome.shell", "enabled-extensions", &list]).await?;
    }
    Ok(())
}

/// `enabled` is like `['a', 'b']`, or `@as []`. `None` if the extension is in it.
fn with_extension(enabled: &str) -> Option<String> {
    let own = format!("'{EXTENSION}'");
    if enabled.contains(&own) {
        return None;
    }
    let others = enabled.trim_start_matches("@as").trim().trim_start_matches('[').trim_end_matches(']').trim();
    Some(if others.is_empty() { format!("[{own}]") } else { format!("[{others}, {own}]") })
}
