//! Finds, starts and stops the command-line tools.

use cg_core::ports::ProviderError;
use rustix::process::{Pid, Signal, kill_process_group};
use std::env;
use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::{Child, Command};

/// How long a tool may take to stop by itself.
const GRACE: Duration = Duration::from_millis(300);

/// A tool given by name, or by path if it contains a slash. A name is looked up at each start, so a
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
            .find(|path| is_executable(path))
            .ok_or_else(|| ProviderError::UserFacing(format!("The {} command is not installed.", name())))
    }
}

fn is_executable(path: &Path) -> bool {
    path.metadata().is_ok_and(|file| file.is_file() && file.permissions().mode() & 0o111 != 0)
}

/// `PATH`, and the usual places for per-user tools: a desktop session often starts without the
/// additions a shell profile makes.
fn search_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = env::var_os("PATH").map(|path| env::split_paths(&path).collect()).unwrap_or_default();
    if let Some(home) = env::home_dir() {
        for dir in [
            ".local/bin",
            ".opencode/bin",
            ".bun/bin",
            ".antigravity/bin",
            ".npm-global/bin",
            ".volta/bin",
            ".cargo/bin",
            ".asdf/shims",
            ".local/share/mise/shims",
            ".local/share/pnpm",
        ] {
            dirs.push(home.join(dir));
        }
        let mut node_versions: Vec<_> = home.join(".nvm/versions/node").read_dir().into_iter().flatten().flatten().collect();
        node_versions.sort_by_key(|version| std::cmp::Reverse(version.file_name()));
        dirs.extend(node_versions.into_iter().map(|version| version.path().join("bin")));
    }
    // Homebrew's folder on a Mac is not known to programs that the Finder starts.
    dirs.extend(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"].map(PathBuf::from));
    let mut seen = std::collections::HashSet::new();
    dirs.retain(|dir| dir.is_absolute() && seen.insert(dir.clone()));
    dirs
}

/// The tool ready to start, in its own process group: many are scripts that start the real program,
/// and a stop has to reach that one too.
pub(super) fn command(program: &Path, args: &[String]) -> Command {
    let mut command = Command::new(program);
    // The tool may be a script that needs `node` or `bun` from the same places.
    let path = env::join_paths(search_dirs()).unwrap_or_else(|_| OsString::from("/usr/local/bin:/usr/bin"));
    command.args(args).env("PATH", path).env("NO_COLOR", "1");
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    command.process_group(0).kill_on_drop(true);
    command
}

/// A running tool that is stopped, with everything it started, when this is dropped.
#[derive(Debug)]
pub(super) struct Running(Option<Child>);

impl Running {
    pub(super) fn start(mut command: Command) -> Result<Self, ProviderError> {
        let child = command.spawn().map_err(|error| ProviderError::Other(format!("Could not start the command: {error}")))?;
        Ok(Self(Some(child)))
    }

    pub(super) fn child(&mut self) -> &mut Child {
        self.0.as_mut().expect("the process is only taken on drop")
    }

    pub(super) fn has_exited(&mut self) -> bool {
        !matches!(self.child().try_wait(), Ok(None))
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let Some(mut child) = self.0.take() else { return };
        // The id is gone once the process was waited for.
        let Some(group) = child.id().and_then(|id| Pid::from_raw(id.cast_signed())) else { return };
        // An error means the group has already ended.
        let _ = kill_process_group(group, Signal::TERM);
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                if tokio::time::timeout(GRACE, child.wait()).await.is_err() {
                    let _ = kill_process_group(group, Signal::KILL);
                }
            });
        } else {
            let _ = kill_process_group(group, Signal::KILL);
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
