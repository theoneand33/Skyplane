use super::{AppIndex, Application};
use async_trait::async_trait;
use std::collections::HashMap;
use std::env::{split_paths, var, var_os};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tokio::process::Command;
use zbus::Variant;

/// New installations appear after this long.
const INDEX_LIFETIME: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, thiserror::Error)]
#[error("{0}")]
pub struct StartError(pub String);

/// Starting things outside Cloudglide.
#[async_trait]
pub trait Programs: Send + Sync {
    /// The installed application a person means by `name`.
    async fn find(&self, name: &str) -> Option<Application>;
    /// The installed application that opens windows with this application id.
    async fn owner(&self, window_app_id: &str) -> Option<Application>;
    async fn start(&self, app: &Application) -> Result<(), StartError>;
    /// Opens a web address in the default browser.
    async fn open_url(&self, url: &str) -> Result<(), StartError>;
    async fn notify(&self, title: &str, message: &str) -> Result<(), StartError>;
    /// What the desktop calls itself, such as `KDE` or `ubuntu:GNOME`.
    fn desktop(&self) -> Option<String>;
}

/// The programs on this computer.
#[derive(Default)]
pub struct System {
    index: Mutex<Option<(Instant, std::sync::Arc<AppIndex>)>>,
}

impl System {
    fn index(&self) -> std::sync::Arc<AppIndex> {
        let mut index = self.index.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        match &*index {
            Some((read_at, apps)) if read_at.elapsed() < INDEX_LIFETIME => apps.clone(),
            _ => {
                let apps = std::sync::Arc::new(AppIndex::read(&application_folders(), &locale(), &desktops()));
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

    async fn owner(&self, window_app_id: &str) -> Option<Application> {
        self.index().owner(window_app_id).cloned()
    }

    async fn start(&self, app: &Application) -> Result<(), StartError> {
        spawn(&app.command)
    }

    async fn open_url(&self, url: &str) -> Result<(), StartError> {
        spawn(&["xdg-open".into(), url.into()])
    }

    async fn notify(&self, title: &str, message: &str) -> Result<(), StartError> {
        let failed = |error: zbus::Error| StartError(format!("The notification was not shown: {error}"));
        let bus = zbus::Connection::session().await.map_err(failed)?;
        let hints = HashMap::from([("desktop-entry", Variant::from("dev.cloudglide.Cloudglide"))]);
        // Notifications may contain markup, and this text comes from the model.
        let message = message.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        let parameters = ("Cloudglide", 0_u32, "", title, message, Vec::<&str>::new(), hints, -1_i32);
        let service = "org.freedesktop.Notifications";
        bus.call_method(Some(service), "/org/freedesktop/Notifications", Some(service), "Notify", &parameters)
            .await
            .map(|_| ())
            .map_err(failed)
    }

    fn desktop(&self) -> Option<String> {
        var("XDG_CURRENT_DESKTOP").ok().filter(|name| !name.is_empty())
    }
}

/// Starts a program that lives on after Cloudglide. The command never goes through a shell.
fn spawn(command: &[String]) -> Result<(), StartError> {
    let mut child = Command::new(&command[0]);
    child.args(&command[1..]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0);
    if let Some(home) = var_os("HOME") {
        child.current_dir(home);
    }
    // Tokio collects the exit status of a dropped child, so none is left as a zombie.
    child.spawn().map(drop).map_err(|error| StartError(format!("Could not start {}: {error}", command[0])))
}

/// The `applications` folders, the user's own first.
fn application_folders() -> Vec<PathBuf> {
    let home = var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let own = var_os("XDG_DATA_HOME").filter(|path| !path.is_empty()).map_or_else(|| home.join(".local/share"), PathBuf::from);
    let shared =
        var_os("XDG_DATA_DIRS").filter(|paths| !paths.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    std::iter::once(own).chain(split_paths(&shared)).map(|folder| folder.join("applications")).collect()
}

/// What this desktop calls itself in `.desktop` files, such as `ubuntu` and then `GNOME`.
fn desktops() -> Vec<String> {
    System::default().desktop().unwrap_or_default().split(':').map(str::to_owned).collect()
}

/// The language for names, such as `es_ES`.
fn locale() -> String {
    let set = ["LC_ALL", "LC_MESSAGES", "LANG"].iter().find_map(|name| var(name).ok().filter(|value| !value.is_empty()));
    set.unwrap_or_default().split(['.', '@']).next().unwrap_or_default().to_owned()
}
