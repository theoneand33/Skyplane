use cg_desktop::downloads::read;
use std::fs;

#[test]
fn unfinished_downloads_are_told_from_finished_ones() {
    let folder = tempfile::tempdir().unwrap();
    for (name, text) in [("a.iso", "whole"), ("b.iso.part", "be"), ("Unconfirmed 12.crdownload", ""), ("notes", "")] {
        fs::write(folder.path().join(name), text).unwrap();
    }
    fs::create_dir(folder.path().join("c.zip.download")).unwrap();
    fs::create_dir(folder.path().join("Pictures")).unwrap();
    let mut found: Vec<_> = read(folder.path()).into_iter().map(|file| (file.name, file.is_partial)).collect();
    found.sort();
    let expected =
        [("Unconfirmed 12.crdownload", true), ("a.iso", false), ("b.iso.part", true), ("c.zip.download", true), ("notes", false)];
    assert_eq!(found, expected.map(|(name, is_partial)| (name.to_owned(), is_partial)));
    assert_eq!(read(&folder.path().join("missing")), []);
}

#[cfg(target_os = "linux")]
#[test]
fn the_folder_is_the_one_that_the_desktop_names() {
    use cg_desktop::downloads::named_in;
    use std::path::{Path, PathBuf};
    let home = Path::new("/home/ana");
    let named = |line: &str| named_in(&format!("# Folders\nXDG_DESKTOP_DIR=\"$HOME/Escritorio\"\n{line}\n"), home);
    assert_eq!(named("XDG_DOWNLOAD_DIR=\"$HOME/Descargas\""), Some(PathBuf::from("/home/ana/Descargas")));
    assert_eq!(named("XDG_DOWNLOAD_DIR=\"/data/new\""), Some(PathBuf::from("/data/new")));
    assert_eq!(named("XDG_DOWNLOAD_DIR=\"new\""), None);
    assert_eq!(named(""), None);
    for home in ["$HOME/", "$HOME", "/home/ana/"] {
        assert_eq!(named(&format!("XDG_DOWNLOAD_DIR=\"{home}\"")), None, "{home}");
    }
}
