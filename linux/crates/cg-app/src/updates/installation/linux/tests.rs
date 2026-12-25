use super::*;
use std::fs::{create_dir_all, read_to_string, write};
use std::os::unix::fs::PermissionsExt;

impl Installation {
    /// The one with this program, outside of an AppImage.
    pub fn at(program: PathBuf) -> Self {
        Self::of(program, None, None)
    }
}

fn script(path: &Path, text: &str) {
    write(path, format!("#!/bin/sh\n{text}\n")).unwrap();
    std::fs::set_permissions(path, PermissionsExt::from_mode(0o755)).unwrap();
}

#[test]
fn only_what_skyplane_can_replace_is_updated_by_itself() {
    let folder = tempfile::tempdir().unwrap();
    let program = folder.path().join("bin/skyplane-desktop");
    create_dir_all(program.parent().unwrap()).unwrap();
    write(&program, "").unwrap();
    assert_eq!(Installation::at(program.clone()).way(), Way::ByHand, "a program alone can be anything");
    for own in &OWN[1..] {
        create_dir_all(folder.path().join(own)).unwrap();
    }
    assert_eq!(Installation::at(program).way(), Way::ByItself);
}

#[test]
fn the_appimage_of_another_program_is_left_alone() {
    let folder = tempfile::tempdir().unwrap();
    let (image, mounted) = (folder.path().join("App.AppImage"), folder.path().join("mounted"));
    let of = |program: PathBuf| Installation::of(program, Some(image.clone()), Some(mounted.clone()));
    let own = of(mounted.join("usr/bin/skyplane-desktop"));
    assert_eq!((own.way(), &own.program), (Way::ByItself, &image));
    let other = of(folder.path().join("target/skyplane-desktop"));
    assert_eq!(other.way(), Way::ByHand);
}

#[tokio::test]
async fn an_appimage_is_replaced_only_by_one_that_runs() {
    let folder = tempfile::tempdir().unwrap();
    let path = |name: &str| folder.path().join(name);
    script(&path("Skyplane.AppImage"), "echo old");
    script(&path("good"), "echo new");
    script(&path("bad"), "exit 1");
    let installation = Installation { program: path("Skyplane.AppImage"), kind: Kind::AppImage };
    let content = || read_to_string(path("Skyplane.AppImage")).unwrap();
    assert!(installation.install(&path("bad")).await.is_err());
    assert!(content().contains("old"));
    installation.install(&path("good")).await.unwrap();
    assert!(content().contains("new"));
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 3, "nothing is left behind");
}
