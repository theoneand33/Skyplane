use super::{check, is_writable, run};
use crate::updates::Way;
use crate::updates::swap::swap;
use semver::Version;
use std::env::{current_exe, var_os};
use std::ffi::OsStr;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Where the .deb and the .rpm put the program.
const PACKAGED: &str = "/usr/bin";
/// What belongs to Skyplane in the folder of the .tar.gz. Its `bin`, `lib` and `share` may hold other programs too.
const OWN: [&str; 3] = ["bin/skyplane-desktop", "lib/skyplane-desktop", "share/doc/skyplane-desktop"];

pub struct Installation {
    /// What starts it. The path of the running file changes once another one takes its place.
    program: PathBuf,
    kind: Kind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Kind {
    AppImage,
    /// The unpacked .tar.gz, with its folder.
    Folder(PathBuf),
    /// Built here, brought by a package, or in a place that only the administrator can write to.
    Other,
}

impl Installation {
    pub fn find() -> Self {
        let Ok(program) = current_exe() else { return Self { program: PathBuf::new(), kind: Kind::Other } };
        Self::of(program, var_os("APPIMAGE").map(PathBuf::from), var_os("APPDIR").map(PathBuf::from))
    }

    /// `image` and `mounted` are what an AppImage says about itself. Programs that were started from another
    /// AppImage have them too.
    fn of(program: PathBuf, image: Option<PathBuf>, mounted: Option<PathBuf>) -> Self {
        if let (Some(image), Some(mounted)) = (image, mounted)
            && program.starts_with(mounted)
        {
            let kind = if image.parent().is_some_and(is_writable) { Kind::AppImage } else { Kind::Other };
            return Self { program: image, kind };
        }
        let kind = unpacked(&program);
        Self { program, kind }
    }

    pub fn way(&self) -> Way {
        match self.kind {
            Kind::AppImage | Kind::Folder(_) => Way::ByItself,
            Kind::Other => Way::ByHand,
        }
    }

    pub fn package(&self, version: &Version) -> Option<String> {
        Some(match self.kind {
            Kind::AppImage => format!("skyplane-desktop-{version}-x86_64.AppImage"),
            Kind::Folder(_) => format!("skyplane-desktop-{version}-linux-x86_64.tar.gz"),
            Kind::Other => return None,
        })
    }

    pub async fn install(&self, package: &Path) -> Result<(), String> {
        match &self.kind {
            Kind::AppImage => self.replace_image(package).await,
            Kind::Folder(folder) => replace_folder(folder, package).await,
            Kind::Other => Err("Skyplane cannot update this installation.".into()),
        }
    }

    async fn replace_image(&self, package: &Path) -> Result<(), String> {
        let folder = self.program.parent().ok_or("The AppImage has no folder.")?;
        let work = work_folder(folder)?;
        let (new, aside) = (work.path().join("new.AppImage"), work.path().join("old"));
        std::fs::create_dir(&aside).map_err(|error| error.to_string())?;
        // Another process, because Linux runs no file that a process still has open for writing, and a command that
        // starts elsewhere in Skyplane at that moment would have it open too.
        run("cp", &["--".as_ref(), package.as_os_str(), new.as_os_str()]).await?;
        run("chmod", &["755".as_ref(), new.as_os_str()]).await?;
        check(&new).await?;
        swap(&[(new, self.program.clone())], &aside).map_err(|error| error.to_string())
    }

    /// Returns only if it fails.
    pub fn start(&self) -> std::io::Result<()> {
        Err(Command::new(&self.program).exec())
    }
}

fn unpacked(program: &Path) -> Kind {
    // It looks the same there, and root can write to it, but the files belong to the package manager.
    if program.parent() == Some(Path::new(PACKAGED)) {
        return Kind::Other;
    }
    let folder = program.parent().and_then(Path::parent).filter(|folder| OWN.iter().all(|own| folder.join(own).exists()));
    // Everything that is replaced is in one of these.
    let is_writable = |folder: &&Path| {
        [*folder, &folder.join("bin"), &folder.join("lib"), &folder.join("share/doc")].map(is_writable) == [true; 4]
    };
    folder.filter(is_writable).map_or(Kind::Other, |folder| Kind::Folder(folder.to_owned()))
}

/// On the disk of the installation, so that files can be moved from there. It is removed in the end.
fn work_folder(folder: &Path) -> Result<tempfile::TempDir, String> {
    tempfile::Builder::new().prefix(".skyplane-update-").tempdir_in(folder).map_err(|error| error.to_string())
}

async fn replace_folder(folder: &Path, package: &Path) -> Result<(), String> {
    let work = work_folder(folder)?;
    let (new, aside) = (work.path().join("new"), work.path().join("old"));
    for folder in [&new, &aside] {
        std::fs::create_dir(folder).map_err(|error| error.to_string())?;
    }
    let arguments: [&OsStr; 5] =
        ["xzf".as_ref(), package.as_os_str(), "-C".as_ref(), new.as_os_str(), "--strip-components=1".as_ref()];
    run("tar", &arguments).await?;
    check(&new.join(OWN[0])).await?;
    swap(&OWN.map(|own| (new.join(own), folder.join(own))), &aside).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests;
