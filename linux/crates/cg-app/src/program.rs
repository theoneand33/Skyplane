//! Which file starts the Skyplane that is running.

use std::env::{current_exe, var_os};
use std::io::Result;
use std::path::PathBuf;

/// The path of the running file changes once another one takes its place, so ask before an update is put there.
pub struct Program {
    pub path: PathBuf,
    /// Whether `path` is an AppImage. The files in one are only there while it runs.
    pub is_image: bool,
}

pub fn running() -> Result<Program> {
    Ok(of(current_exe()?, var_os("APPIMAGE").map(PathBuf::from), var_os("APPDIR").map(PathBuf::from)))
}

/// `image` and `mounted` are what an AppImage says about itself. Programs that were started from another
/// AppImage have them too.
fn of(file: PathBuf, image: Option<PathBuf>, mounted: Option<PathBuf>) -> Program {
    // The system tells the real place of the running file, and the mount can be given through a link.
    let is_in = |mounted: &PathBuf| file.starts_with(mounted.canonicalize().as_ref().unwrap_or(mounted));
    match (image, mounted) {
        (Some(image), Some(mounted)) if is_in(&mounted) => Program { path: image, is_image: true },
        _ => Program { path: file, is_image: false },
    }
}

#[test]
fn another_appimage_does_not_count() {
    let started = |file: &str| {
        let program = of(file.into(), Some("/apps/Some.AppImage".into()), Some("/tmp/.mount_Some".into()));
        (program.path, program.is_image)
    };
    assert_eq!(started("/tmp/.mount_Some/usr/bin/skyplane-desktop"), ("/apps/Some.AppImage".into(), true));
    assert_eq!(started("/opt/skyplane/bin/skyplane-desktop"), ("/opt/skyplane/bin/skyplane-desktop".into(), false));
}

#[test]
fn an_appimage_is_known_through_a_link_to_its_mount() {
    let folder = tempfile::tempdir().unwrap();
    let real = folder.path().canonicalize().unwrap().join("mount");
    let link = folder.path().join("link");
    std::fs::create_dir(&real).unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    assert!(of(real.join("skyplane-desktop"), Some("/apps/Skyplane.AppImage".into()), Some(link)).is_image);
}
