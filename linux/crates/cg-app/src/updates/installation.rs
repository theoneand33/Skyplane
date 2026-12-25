//! The copy of Skyplane that is running: which package it came from, and how to put another version in its place.
//!
//! Each system has an `Installation` with the same functions:
//! - `find` looks at where this program is.
//! - `way` says whether installing needs the user.
//! - `package` names the file of a release that fits, or `None` if none does.
//! - `install` puts that file in place, and leaves this version as it is if that fails.
//! - `start` runs the installed version once this one has let go of everything.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "linux")]
pub use linux::Installation;
#[cfg(target_os = "macos")]
pub use macos::Installation;
#[cfg(target_os = "windows")]
pub use windows::Installation;

#[cfg(unix)]
use std::ffi::OsStr;
#[cfg(unix)]
use std::path::Path;

/// How long the new version may take to say which one it is.
#[cfg(unix)]
const ANSWER_LIMIT: std::time::Duration = std::time::Duration::from_secs(30);

/// Runs a command to its end. The problem is the last thing it said.
#[cfg(unix)]
async fn run(program: impl AsRef<OsStr>, arguments: &[&OsStr]) -> Result<String, String> {
    let program = program.as_ref();
    let mut command = tokio::process::Command::new(program);
    let output = command.args(arguments).stdin(std::process::Stdio::null()).kill_on_drop(true).output().await;
    let output = output.map_err(|error| format!("{} does not start: {error}", program.display()))?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    let said = String::from_utf8_lossy(&output.stderr);
    let last = said.lines().rev().find(|line| !line.trim().is_empty());
    Err(last.map_or_else(|| format!("{} ended with {}", program.display(), output.status), |line| line.trim().to_owned()))
}

/// A new version may need a newer system than this one. Then the old one has to stay.
#[cfg(unix)]
async fn check(program: &Path) -> Result<(), String> {
    let ran = tokio::time::timeout(ANSWER_LIMIT, run(program, &["--version".as_ref()])).await;
    let ran = ran.unwrap_or_else(|_| Err("it does not answer".into()));
    ran.map(|_| ()).map_err(|problem| format!("The new version does not run on this computer: {problem}"))
}

/// Whether files in the folder can be replaced.
#[cfg(unix)]
fn is_writable(folder: &Path) -> bool {
    tempfile::tempfile_in(folder).is_ok()
}
