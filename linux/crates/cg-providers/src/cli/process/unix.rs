use super::GRACE;
use rustix::process::{Pid, Signal, kill_process_group};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use tokio::process::{Child, Command};

/// What to start for the tool at `path`, if there is one.
pub(super) fn runnable(path: PathBuf) -> Option<PathBuf> {
    path.metadata().is_ok_and(|file| file.is_file() && file.permissions().mode() & 0o111 != 0).then_some(path)
}

/// Where tools are that the user installed.
pub(super) fn usual_dirs(home: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(home) = home {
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
    dirs
}

/// Gives the tool a process group of its own.
pub(super) fn separate(command: &mut Command) {
    command.process_group(0);
}

/// A process and everything it started: its process group.
#[derive(Debug)]
pub(super) struct Family(Option<Pid>);

impl Family {
    pub(super) fn of(child: &Child) -> std::io::Result<Self> {
        Ok(Self(child.id().and_then(|id| Pid::from_raw(id.cast_signed()))))
    }

    /// Asks it to stop, and makes it stop if it takes too long.
    pub(super) fn stop(self, mut child: Child) {
        // The id is gone once the process was waited for.
        let Some(group) = self.0.filter(|_| child.id().is_some()) else { return };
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
