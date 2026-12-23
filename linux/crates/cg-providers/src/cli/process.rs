//! Finds, starts and stops the command-line tools.

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
use self::unix::{Family, runnable, separate, usual_dirs};
#[cfg(windows)]
use self::windows::{Family, runnable, separate, usual_dirs};

use cg_core::ports::ProviderError;
use std::env;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::{Child, Command};

/// How long a tool may take to stop by itself.
const GRACE: Duration = Duration::from_millis(300);

/// A tool given by name, or by path if that has a folder. A name is looked up at each start, so a
/// tool that was just installed is found.
#[derive(Debug, Clone)]
pub struct Program(pub PathBuf);

impl Program {
    pub fn find(&self) -> Result<PathBuf, ProviderError> {
        let candidates = if self.0.components().count() > 1 {
            vec![self.0.clone()]
        } else {
            search_dirs().into_iter().map(|dir| dir.join(&self.0)).collect()
        };
        let name = || self.0.file_name().unwrap_or(self.0.as_os_str()).to_string_lossy().into_owned();
        candidates
            .into_iter()
            .find_map(runnable)
            .ok_or_else(|| ProviderError::UserFacing(format!("The {} command is not installed.", name())))
    }
}

/// `PATH`, and the usual places for per-user tools: a desktop session often starts without the
/// additions a shell profile makes.
fn search_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = env::var_os("PATH").map(|path| env::split_paths(&path).collect()).unwrap_or_default();
    dirs.extend(usual_dirs(env::home_dir().as_deref()));
    let mut seen = std::collections::HashSet::new();
    dirs.retain(|dir| dir.is_absolute() && seen.insert(dir.clone()));
    dirs
}

/// The tool ready to start, apart from Skyplane: many are scripts that start the real program, and a stop has to
/// reach that one too.
pub(super) fn command(program: &Path, args: &[String]) -> Command {
    let mut command = Command::new(program);
    // The tool may be a script that needs `node` or `bun` from the same places.
    if let Ok(path) = env::join_paths(search_dirs()) {
        command.env("PATH", path);
    }
    command.args(args).env("NO_COLOR", "1");
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    command.kill_on_drop(true);
    separate(&mut command);
    command
}

/// A running tool that is stopped, with everything it started, when this is dropped.
#[derive(Debug)]
pub(super) struct Running(Option<(Child, Family)>);

impl Running {
    pub(super) fn start(mut command: Command) -> Result<Self, ProviderError> {
        let started = command.spawn().and_then(|child| Family::of(&child).map(|family| (child, family)));
        let started = started.map_err(|error| ProviderError::Other(format!("Could not start the command: {error}")))?;
        Ok(Self(Some(started)))
    }

    pub(super) fn child(&mut self) -> &mut Child {
        &mut self.0.as_mut().expect("the process is only taken on drop").0
    }

    pub(super) fn has_exited(&mut self) -> bool {
        !matches!(self.child().try_wait(), Ok(None))
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some((child, family)) = self.0.take() {
            family.stop(child);
        }
    }
}

#[derive(Debug)]
pub(super) struct Output {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

/// Runs a short command to its end.
pub(super) async fn run(program: &Path, args: &[String], limit: Duration) -> Result<Output, ProviderError> {
    let mut command = command(program, args);
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut running = Running::start(command)?;
    let child = running.child();
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    let finish = async { tokio::join!(read_all(stdout), read_all(stderr), child.wait()) };
    let (stdout, stderr, status) =
        tokio::time::timeout(limit, finish).await.map_err(|_| ProviderError::Other("The command took too long".into()))?;
    Ok(Output { ok: status.is_ok_and(|status| status.success()), stdout, stderr })
}

async fn read_all(pipe: Option<impl AsyncRead + Unpin>) -> String {
    let mut bytes = Vec::new();
    if let Some(mut pipe) = pipe {
        // What arrived before an error is still useful.
        let _ = pipe.read_to_end(&mut bytes).await;
    }
    String::from_utf8_lossy(&bytes).into_owned()
}
