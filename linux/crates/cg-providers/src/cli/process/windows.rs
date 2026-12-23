#![allow(unsafe_code)]

use super::GRACE;
use std::env::var_os;
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::time::Instant;
use tokio::process::{Child, Command};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_BASIC_LIMIT_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectBasicProcessIdList,
    JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
};
use windows::Win32::System::Threading::{CREATE_NO_WINDOW, OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};

/// What Windows can start. npm also leaves a script without an ending for Unix shells.
const ENDINGS: [&str; 3] = ["exe", "cmd", "bat"];

/// What to start for the tool at `path`, if there is one. Its ending may be left out.
pub(super) fn runnable(path: PathBuf) -> Option<PathBuf> {
    let ends = |ending: &&str| path.extension().is_some_and(|own| own.eq_ignore_ascii_case(ending));
    let found = if ENDINGS.iter().any(ends) {
        Some(path.clone()).filter(|path| path.is_file())
    } else {
        ENDINGS.iter().find_map(|ending| {
            let mut name = path.clone().into_os_string();
            name.push(".");
            name.push(ending);
            Some(PathBuf::from(name)).filter(|path| path.is_file())
        })
    }?;
    Some(behind(&found).unwrap_or(found))
}

/// The program that a batch file of npm or pnpm does nothing but start. A batch file takes no arguments with quotes
/// or line breaks, which the instructions for the model have.
fn behind(script: &Path) -> Option<PathBuf> {
    if script.extension().is_some_and(|ending| ending.eq_ignore_ascii_case("exe")) {
        return None;
    }
    let text = std::fs::read_to_string(script).ok()?;
    let programs = text.split('"').filter_map(|part| {
        // The script's own folder
        let place = part.strip_prefix(r"%dp0%\").or(part.strip_prefix(r"%~dp0\"))?;
        // What is outside of a package is `node.exe`, which starts a script.
        let is_program = place.contains("node_modules") && place.to_ascii_lowercase().ends_with(".exe");
        is_program.then(|| script.with_file_name(place))
    });
    programs.into_iter().find(|program| program.is_file())
}

/// Where tools are that the user installed.
pub(super) fn usual_dirs(home: Option<&Path>) -> Vec<PathBuf> {
    let below = |variable: &str, dirs: &[&str]| {
        let folder = var_os(variable).map(PathBuf::from);
        folder.into_iter().flat_map(|folder| dirs.iter().map(|dir| folder.join(dir)).collect::<Vec<_>>()).collect::<Vec<_>>()
    };
    let own = [r".local\bin", r".opencode\bin", r".bun\bin", r".volta\bin", r".cargo\bin", r"scoop\shims"];
    let mut dirs: Vec<PathBuf> = home.into_iter().flat_map(|home| own.map(|dir| home.join(dir))).collect();
    dirs.extend(below("APPDATA", &["npm"]));
    dirs.extend(below("LOCALAPPDATA", &["pnpm", "cursor-agent", r"Microsoft\WinGet\Links", r"Microsoft\WindowsApps"]));
    dirs.extend(below("ProgramFiles", &["nodejs"]));
    dirs.extend(below("SystemRoot", &["System32"]));
    dirs
}

/// Keeps the tool from opening a console window.
pub(super) fn separate(command: &mut Command) {
    command.creation_flags(CREATE_NO_WINDOW.0);
}

/// A process and everything it started: a job, which Windows ends when Skyplane itself ends too.
#[derive(Debug)]
pub(super) struct Family(OwnedHandle);

impl Family {
    /// What `child` starts from now on belongs to it. It has not had the time to start anything yet.
    pub(super) fn of(child: &Child) -> io::Result<Self> {
        // SAFETY: the new handle belongs to nobody else.
        unsafe {
            let family = Self(OwnedHandle::from_raw_handle(CreateJobObjectW(None, None)?.0));
            family.limit(JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE)?;
            if let Some(process) = child.raw_handle() {
                // It is refused for a process that has already ended, which leaves nothing to stop.
                let _ = AssignProcessToJobObject(family.job(), HANDLE(process));
            }
            Ok(family)
        }
    }

    fn job(&self) -> HANDLE {
        HANDLE(self.0.as_raw_handle())
    }

    fn limit(&self, flags: JOB_OBJECT_LIMIT) -> windows::core::Result<()> {
        let limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION {
            BasicLimitInformation: JOBOBJECT_BASIC_LIMIT_INFORMATION { LimitFlags: flags, ..Default::default() },
            ..Default::default()
        };
        let size = size_of_val(&limits) as u32;
        // SAFETY: the job is open, and `limits` has the size that is given.
        unsafe { SetInformationJobObject(self.job(), JobObjectExtendedLimitInformation, (&raw const limits).cast(), size) }
    }

    fn members(&self) -> Vec<OwnedHandle> {
        /// The system's own type for this has room for one.
        #[repr(C)]
        struct Members {
            all: u32,
            listed: u32,
            ids: [usize; 64],
        }
        let mut members = Members { all: 0, listed: 0, ids: [0; 64] };
        let size = size_of_val(&members) as u32;
        // SAFETY: `members` has the size that is given, and each new handle belongs to nobody else.
        unsafe {
            // When there are more, this is an error and lists as many as fit.
            let _ =
                QueryInformationJobObject(Some(self.job()), JobObjectBasicProcessIdList, (&raw mut members).cast(), size, None);
            let ids = members.ids.iter().take(members.listed as usize);
            // One that has ended by now cannot be opened.
            let open = |id: &usize| OpenProcess(PROCESS_SYNCHRONIZE, false, *id as u32).ok();
            ids.filter_map(open).map(|process| OwnedHandle::from_raw_handle(process.0)).collect()
        }
    }

    /// Ends it, and waits for that: a process keeps its working folder from being deleted until it is gone. The job
    /// itself no longer counts it a little earlier.
    pub(super) fn stop(self, child: Child) {
        // The id is gone once the process was waited for. What it left behind stays, such as the browser of a sign-in.
        if child.id().is_none() {
            let _ = self.limit(JOB_OBJECT_LIMIT::default());
            return;
        }
        let members = self.members();
        // SAFETY: the job is open.
        let _ = unsafe { TerminateJobObject(self.job(), 1) };
        let deadline = Instant::now() + GRACE;
        for member in members {
            let left = deadline.saturating_duration_since(Instant::now());
            // SAFETY: the process is open.
            unsafe { WaitForSingleObject(HANDLE(member.as_raw_handle()), left.as_millis() as u32) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_script_of_npm_leads_to_its_program() {
        let folder = tempfile::tempdir().unwrap();
        let program = folder.path().join(r"node_modules\@anthropic-ai\claude-code\bin\claude.exe");
        std::fs::create_dir_all(program.parent().unwrap()).unwrap();
        std::fs::write(&program, "").unwrap();
        let script =
            |name: &str, line: &str| std::fs::write(folder.path().join(name), format!("@ECHO off\r\n{line}\r\n")).unwrap();
        script("claude", "#!/bin/sh");
        script("claude.cmd", r#""%dp0%\node_modules\@anthropic-ai\claude-code\bin\claude.exe"   %*"#);
        script("codex.cmd", r#"IF EXIST "%dp0%\node.exe" ("%dp0%\node.exe" "%dp0%\node_modules\@openai\codex\bin\codex.js" %*)"#);
        assert_eq!(runnable(folder.path().join("claude")), Some(program));
        let codex = folder.path().join("codex.cmd");
        assert_eq!(runnable(folder.path().join("codex")), Some(codex.clone()));
        assert_eq!(runnable(codex.clone()), Some(codex));
        assert_eq!(runnable(folder.path().join("devin")), None);
    }
}
