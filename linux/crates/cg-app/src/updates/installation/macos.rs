use super::{check, is_writable, run};
use crate::updates::Way;
use crate::updates::swap::swap;
use semver::Version;
use std::env::current_exe;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;

pub struct Installation {
    /// `None` if it does not run from an application that can be replaced, such as one on the disk image.
    app: Option<PathBuf>,
}

impl Installation {
    pub fn find() -> Self {
        let app = current_exe().ok().and_then(|program| Some(program.ancestors().nth(3)?.to_owned()));
        let is_replaceable = |app: &PathBuf| app.extension() == Some(OsStr::new("app")) && app.parent().is_some_and(is_writable);
        Self { app: app.filter(is_replaceable) }
    }

    pub fn way(&self) -> Way {
        // The releases have no Developer ID, so for macOS each version is another application.
        const PERMISSIONS: &str = "After the restart, macOS asks for the permissions again.";
        if self.app.is_some() { Way::Asking(PERMISSIONS) } else { Way::ByHand }
    }

    pub fn package(&self, version: &Version) -> Option<String> {
        self.app.as_ref().map(|_| format!("skyplane-desktop-{version}-macos-arm64.dmg"))
    }

    pub async fn install(&self, package: &Path) -> Result<(), String> {
        let app = self.app.as_ref().ok_or("Skyplane cannot update this installation.")?;
        let folder = app.parent().ok_or("The application has no folder.")?;
        // On the disk of the installation, so that the application can be moved from there. It is removed in the end.
        let work = tempfile::Builder::new().prefix(".skyplane-update-").tempdir_in(folder);
        let work = work.map_err(|error| error.to_string())?;
        let [disk, aside] = ["disk", "old"].map(|name| work.path().join(name));
        for folder in [&disk, &aside] {
            std::fs::create_dir(folder).map_err(|error| error.to_string())?;
        }
        let new = work.path().join("Skyplane.app");
        let options = ["attach", "-readonly", "-nobrowse", "-noautoopen", "-quiet", "-mountpoint"].map(OsStr::new);
        run("/usr/bin/hdiutil", &[&options[..], &[disk.as_os_str(), package.as_os_str()]].concat()).await?;
        let copied = run("/usr/bin/ditto", &[disk.join("Skyplane.app").as_os_str(), new.as_os_str()]).await;
        run("/usr/bin/hdiutil", &["detach".as_ref(), "-force".as_ref(), "-quiet".as_ref(), disk.as_os_str()]).await?;
        copied?;
        let options = ["--verify", "--deep", "--strict"].map(OsStr::new);
        run("/usr/bin/codesign", &[&options[..], &[new.as_os_str()]].concat()).await?;
        check(&new.join("Contents/MacOS/Skyplane")).await?;
        swap(&[(new, app.clone())], &aside).map_err(|error| error.to_string())
    }

    /// macOS gives permissions to an application only if the system itself has opened it, and it would show this one
    /// instead of opening the new one while this one is still running.
    pub fn start(&self) -> std::io::Result<()> {
        let Some(app) = &self.app else { return Ok(()) };
        const OPEN: &str = r#"while kill -0 "$1" 2>/dev/null; do sleep 0.2; done; exec open "$2""#;
        Command::new("/bin/sh").args(["-c", OPEN, "sh", &std::process::id().to_string()]).arg(app).spawn().map(|_| ())
    }
}
