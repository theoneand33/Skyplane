#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "windows")]
use self::windows as platform;
#[cfg(target_os = "linux")]
use linux as platform;
#[cfg(target_os = "macos")]
use macos as platform;

use super::{AppIndex, Application};
use async_trait::async_trait;
use cg_core::ports::Installed;
use std::env::home_dir;
use std::process::Stdio;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tokio::process::Command;

/// New installations appear after this long.
const INDEX_LIFETIME: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, thiserror::Error)]
#[error("{0}")]
pub struct StartError(pub String);

/// Starting things outside Skyplane.
#[async_trait]
pub trait Programs: Send + Sync {
    /// The installed application a person means by `name`.
    async fn find(&self, name: &str) -> Option<Application>;
    /// What a person means by `name`, if it is certain.
    async fn installed(&self, name: &str) -> Installed;
    /// The installed application that opens windows with this application id.
    async fn owner(&self, window_app_id: &str) -> Option<Application>;
    async fn start(&self, app: &Application) -> Result<(), StartError>;
    /// Opens a web address in the default browser.
    async fn open_url(&self, url: &str) -> Result<(), StartError>;
    /// The default browser. `None` if it is not known.
    async fn browser(&self) -> Option<Application>;
    async fn notify(&self, title: &str, message: &str) -> Result<(), StartError>;
    /// What the desktop calls itself, such as `KDE`, `ubuntu:GNOME`, `macOS 15.2` or
    /// `Windows 11 (build 26100)`.
    fn desktop(&self) -> Option<String>;
}

/// The programs on this computer.
#[derive(Default)]
pub struct System {
    index: Mutex<Option<(Instant, std::sync::Arc<AppIndex>)>>,
}

impl System {
    /// The installed applications. This reads files, and can take a moment.
    pub fn applications(&self) -> Vec<Application> {
        self.index().all().to_vec()
    }

    fn index(&self) -> std::sync::Arc<AppIndex> {
        let mut index = self.index.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        match &*index {
            Some((read_at, apps)) if read_at.elapsed() < INDEX_LIFETIME => apps.clone(),
            _ => {
                let apps = std::sync::Arc::new(platform::installed());
                *index = Some((Instant::now(), apps.clone()));
                apps
            }
        }
    }
}

#[async_trait]
impl Programs for System {
    async fn find(&self, name: &str) -> Option<Application> {
        self.index().find(name).cloned()
    }

    async fn installed(&self, name: &str) -> Installed {
        self.index().installed(name)
    }

    async fn owner(&self, window_app_id: &str) -> Option<Application> {
        self.index().owner(window_app_id).cloned()
    }

    async fn start(&self, app: &Application) -> Result<(), StartError> {
        spawn(&app.command)
    }

    async fn open_url(&self, url: &str) -> Result<(), StartError> {
        platform::open(url)
    }

    async fn browser(&self) -> Option<Application> {
        let id = platform::browser().await?;
        self.index().owner(&id).cloned()
    }

    async fn notify(&self, title: &str, message: &str) -> Result<(), StartError> {
        platform::notify(title, message).await
    }

    fn desktop(&self) -> Option<String> {
        platform::desktop()
    }
}

/// Starts a program that lives on after Skyplane. The command never goes through a shell.
fn spawn(command: &[String]) -> Result<(), StartError> {
    let mut child = Command::new(&command[0]);
    child.args(&command[1..]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // Ctrl+C in the terminal of Skyplane is not meant for it.
    #[cfg(unix)]
    child.process_group(0);
    if let Some(home) = home_dir() {
        child.current_dir(home);
    }
    // Tokio collects the exit status of a dropped child, so none is left as a zombie.
    child.spawn().map(drop).map_err(|error| StartError(format!("Could not start {}: {error}", command[0])))
}
