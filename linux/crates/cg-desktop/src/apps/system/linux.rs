use super::{StartError, spawn};
use crate::apps::AppIndex;
use std::collections::HashMap;
use std::env::{split_paths, var, var_os};
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;
use zbus::Variant;

/// Opens an address with the application for it.
pub fn open(address: &str) -> Result<(), StartError> {
    spawn(&["xdg-open".into(), address.into()])
}

pub fn installed() -> AppIndex {
    AppIndex::read(&application_folders(), &locale(), &desktops())
}

/// The id of the default browser.
pub async fn browser() -> Option<String> {
    const LIMIT: Duration = Duration::from_secs(3);
    let mut command = Command::new("xdg-settings");
    command.args(["get", "default-web-browser"]).stdin(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true);
    let answer = tokio::time::timeout(LIMIT, command.output()).await.ok()?.ok()?;
    Some(String::from_utf8(answer.stdout).ok()?.trim().strip_suffix(".desktop")?.to_owned())
}

pub fn desktop() -> Option<String> {
    var("XDG_CURRENT_DESKTOP").ok().filter(|name| !name.is_empty())
}

pub async fn notify(title: &str, message: &str) -> Result<(), StartError> {
    let failed = |error: zbus::Error| StartError(format!("The notification was not shown: {error}"));
    let bus = zbus::Connection::session().await.map_err(failed)?;
    let hints = HashMap::from([("desktop-entry", Variant::from("io.github.theoneand33.Skyplane"))]);
    // Notifications may contain markup, and this text comes from the model.
    let message = message.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let parameters = ("Skyplane", 0_u32, "", title, message, Vec::<&str>::new(), hints, -1_i32);
    let service = "org.freedesktop.Notifications";
    bus.call_method(Some(service), "/org/freedesktop/Notifications", Some(service), "Notify", &parameters)
        .await
        .map(|_| ())
        .map_err(failed)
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
    desktop().unwrap_or_default().split(':').map(str::to_owned).collect()
}

/// The language for names, such as `es_ES`.
fn locale() -> String {
    let set = ["LC_ALL", "LC_MESSAGES", "LANG"].iter().find_map(|name| var(name).ok().filter(|value| !value.is_empty()));
    set.unwrap_or_default().split(['.', '@']).next().unwrap_or_default().to_owned()
}
