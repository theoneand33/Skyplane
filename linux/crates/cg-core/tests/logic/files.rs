use cg_core::file_drop::{DropError, canonical_paths, resolve, sensitivity_reason, source_point};
use cg_core::models::{Point2D, Rect2D};
use std::fs;
use std::path::{Path, PathBuf};

fn paths(paths: &[&str]) -> Vec<String> {
    paths.iter().map(|p| (*p).to_owned()).collect()
}

/// A folder with a video and a photo. The path is the real one, as `resolve` returns it.
fn folder() -> (tempfile::TempDir, PathBuf) {
    let folder = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(folder.path()).unwrap();
    let root = PathBuf::from(root.to_str().unwrap().trim_start_matches(r"\\?\"));
    fs::write(root.join("Vacation Clip.mp4"), "video").unwrap();
    fs::write(root.join("photo.jpg"), "photo").unwrap();
    (folder, root)
}

#[test]
fn files_resolve_in_order_and_once() {
    let (_folder, root) = folder();
    let (video, photo) = (root.join("Vacation Clip.mp4"), root.join("photo.jpg"));
    let (v, p) = (video.to_str().unwrap(), photo.to_str().unwrap());
    assert_eq!(resolve(&paths(&[v, &format!("  {p}  "), v]), &root), Ok(vec![video.clone(), photo.clone()]));
    let url = v.replace(' ', "%20").replace('\\', "/");
    let url = format!("file:///{}", url.trim_start_matches('/'));
    assert_eq!(resolve(&paths(&[&url]), &root), Ok(vec![video]));
    for spelling in ["~/photo.jpg", &format!("\"{p}\""), "~/./x/../photo.jpg"] {
        assert_eq!(resolve(&paths(&[spelling]), &root), Ok(vec![photo.clone()]), "{spelling}");
    }
}

/// Windows lets only administrators and developers make links.
#[cfg(unix)]
#[test]
fn a_link_is_replaced_by_the_file_it_leads_to_now() {
    let (_folder, root) = folder();
    std::os::unix::fs::symlink(root.join("photo.jpg"), root.join("link.jpg")).unwrap();
    assert_eq!(resolve(&paths(&["~/link.jpg"]), &root), Ok(vec![root.join("photo.jpg")]));
}

#[test]
fn everything_but_existing_files_is_refused() {
    let (_folder, root) = folder();
    let failure = |raw: &[&str]| resolve(&paths(raw), &root).unwrap_err();
    assert_eq!(failure(&[]), DropError::NoFiles);
    assert_eq!(failure(&["~"]), DropError::NotAFile("~".into()));
    assert_eq!(failure(&["Movies/clip.mp4"]), DropError::NotAbsolute("Movies/clip.mp4".into()));
    assert_eq!(failure(&["~/photo.jpg"; 21]), DropError::TooManyFiles(21));

    let missing = failure(&["~/vacation clip.mov"]);
    assert_eq!(missing.to_string(), "File not found: ~/vacation clip.mov. Similar names in the same folder: Vacation Clip.mp4");
}

#[cfg(unix)]
#[test]
fn spellings_of_one_path_are_equal() {
    let home = Path::new("/home/tester");
    assert_eq!(canonical_paths(&paths(&["~/a.jpg", "/home/tester/a.jpg", " "]), home), ["/home/tester/a.jpg"]);
}

#[cfg(windows)]
#[test]
fn spellings_of_one_windows_path_are_equal() {
    let home = Path::new(r"C:\Users\tester");
    let spellings = paths(&["~/a.jpg", r"~\a.jpg", "C:/Users/tester/a.jpg", r"C:\Users\tester\x\..\a.jpg"]);
    assert_eq!(canonical_paths(&spellings, home), [r"C:\Users\tester\a.jpg"]);
}

/// Windows would tell the other computer who the user is.
#[cfg(windows)]
#[test]
fn files_of_other_computers_are_not_even_looked_for() {
    for elsewhere in [r"\\server\share\a.jpg", "//server/share/a.jpg", r"\\?\UNC\server\share\a.jpg", "file://server/share/a.jpg"]
    {
        let refused = resolve(&paths(&[elsewhere]), Path::new(r"C:\Users\tester"));
        assert_eq!(refused, Err(DropError::NotAbsolute(elsewhere.into())));
    }
}

#[cfg(windows)]
#[test]
fn private_windows_files_are_recognised() {
    let home = Path::new(r"C:\Users\tester");
    for private in [
        "~/.ssh/id_ed25519",
        r"~\AppData\Roaming\Skyplane\settings.json",
        r"c:\users\TESTER\appdata\local\x.txt",
        r"C:\Windows\System32\config\SAM",
        r"C:\ProgramData\x.txt",
        "~/Documents/passwords.KDBX",
        "~",
    ] {
        assert!(sensitivity_reason(private, home).is_some(), "{private}");
    }
    for ordinary in ["~/Videos/Vacation Clip.mp4", r"C:\dev\notes.txt", r"D:\Windows photos\a.jpg"] {
        assert_eq!(sensitivity_reason(ordinary, home), None, "{ordinary}");
    }
}

#[cfg(unix)]
#[test]
fn private_files_are_recognised() {
    let home = Path::new("/home/tester");
    for private in [
        "~/.ssh/id_ed25519",
        "~/.local/share/kwalletd/kdewallet.kwl",
        "~/Projects/app/.env",
        "~/Desktop/server.pem",
        "~/Desktop/server.key",
        "~/Documents/passwords.kdbx",
        "/etc/passwd",
        "/run/user/1000/bus",
        "~",
        "~/Pictures/../.netrc",
        "/srv/app/.env.production",
        "/srv/app/Credentials.json",
        "/media/usb/id_ed25519",
        "file:///home/tester/.ssh/config",
    ] {
        assert!(sensitivity_reason(private, home).is_some(), "{private}");
    }
    for ordinary in
        ["~/Videos/Vacation Clip.mp4", "~/Downloads/photo.jpg", "~/Documents/deck.key.pdf", "/run/media/tester/USB/a.pdf"]
    {
        assert_eq!(sensitivity_reason(ordinary, home), None, "{ordinary}");
    }
}

#[cfg(unix)]
#[test]
fn a_harmless_link_to_a_hidden_file_is_private() {
    let (_folder, home) = folder();
    fs::create_dir(home.join(".ssh")).unwrap();
    fs::write(home.join(".ssh/config"), "Host *").unwrap();
    std::os::unix::fs::symlink(home.join(".ssh/config"), home.join("notes.txt")).unwrap();
    assert!(sensitivity_reason("~/notes.txt", &home).is_some());
}

#[test]
fn the_drag_starts_beside_the_target_on_its_display() {
    let display = Rect2D::new(0.0, 0.0, 2560.0, 1440.0);
    let near = |x, y| source_point(Point2D::new(x, y), display);
    assert_eq!(near(1200.0, 600.0), Point2D::new(1040.0, 600.0));
    assert_eq!(near(40.0, 600.0), Point2D::new(200.0, 600.0));
    assert_eq!(near(1200.0, 2.0).y, 24.0);
    let left = Rect2D::new(-1920.0, 0.0, 1920.0, 1080.0);
    assert!(left.contains(source_point(Point2D::new(-1900.0, 500.0), left)));
}
