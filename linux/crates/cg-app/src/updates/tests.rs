use super::*;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;

/// A release with these files, each of them with a checksum.
fn release(tag: &str, files: &[&str]) -> Published {
    let asset = |name: &&str| Asset {
        name: name.to_string(),
        browser_download_url: format!("https://example.com/{name}"),
        size: 1,
        digest: Some("sha256:00".into()),
    };
    Published { tag_name: tag.into(), draft: false, prerelease: false, assets: files.iter().map(asset).collect() }
}

fn found(releases: Vec<Published>) -> Option<String> {
    let current = Version::new(0, 9, 0);
    newest(releases, &current, |version| Some(format!("app-{version}"))).map(|release| release.version.to_string())
}

#[test]
fn the_highest_newer_version_counts() {
    let releases = |tags: &[&str]| {
        tags.iter()
            .map(|tag| release(tag, &[&format!("app-{}", tag.trim_start_matches("linux-").trim_start_matches('v'))]))
            .collect()
    };
    assert_eq!(found(releases(&["v0.9.1", "v0.10.0", "v0.8.0"])).as_deref(), Some("0.10.0"));
    assert_eq!(found(releases(&["linux-v0.9.2", "v0.9.1"])).as_deref(), Some("0.9.2"));
    assert_eq!(found(releases(&["v0.9.0", "v0.8.0", "v1.0.0-rc.1", "nightly"])), None);
}

#[test]
fn a_release_counts_only_once_its_package_is_there() {
    let without_checksum = || {
        let mut release = release("v0.9.4", &["app-0.9.4"]);
        release.assets[0].digest = None;
        release
    };
    let draft = Published { draft: true, ..release("v0.9.5", &["app-0.9.5"]) };
    let prerelease = Published { prerelease: true, ..release("v0.9.6", &["app-0.9.6"]) };
    let releases = vec![prerelease, draft, without_checksum(), release("v0.9.3", &["other"]), release("v0.9.1", &["app-0.9.1"])];
    assert_eq!(found(releases).as_deref(), Some("0.9.1"));
}

/// Answers each request with what is there for its path.
fn server(answers: Vec<(&'static str, Vec<u8>)>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for connection in listener.incoming() {
            let (mut connection, mut request) = (connection.unwrap(), [0; 4096]);
            let length = connection.read(&mut request).unwrap();
            let request = String::from_utf8_lossy(&request[..length]).into_owned();
            let path = request.split(' ').nth(1).unwrap();
            let body = answers.iter().find(|(known, _)| *known == path).map_or(&[][..], |(_, body)| body);
            let status = if body.is_empty() { "404 Not Found" } else { "200 OK" };
            write!(connection, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
            connection.write_all(body).unwrap();
        }
    });
    address
}

fn updater(folder: &Path, installation: Installation, releases: String) -> Updater {
    let current = Version::new(0, 9, 0);
    Updater { installation, current, folder: folder.join("updates"), releases, client: reqwest::Client::new() }
}

#[tokio::test]
async fn github_can_be_out_of_reach() {
    let folder = tempfile::tempdir().unwrap();
    let updater = updater(folder.path(), Installation::find(), format!("{}/releases", server(Vec::new())));
    assert!(updater.find().await.unwrap_err().contains("could not be asked"));
}

/// The way of an update on Linux, from the release to the new program.
#[cfg(target_os = "linux")]
mod from_release_to_program {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::fs::{create_dir_all, read_to_string, write};
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    /// Stands in for the program. It says its version, or fails.
    fn put_program(folder: &Path, version: &str, works: bool) {
        for own in ["bin", "lib/skyplane-desktop", "share/doc/skyplane-desktop"] {
            create_dir_all(folder.join(own)).unwrap();
        }
        let ends = if works { "exit 0" } else { "echo no such library >&2; exit 1" };
        write(folder.join("bin/skyplane-desktop"), format!("#!/bin/sh\necho {version}\n{ends}\n")).unwrap();
        std::fs::set_permissions(folder.join("bin/skyplane-desktop"), PermissionsExt::from_mode(0o755)).unwrap();
        write(folder.join("lib/skyplane-desktop/library"), version).unwrap();
        write(folder.join("share/doc/skyplane-desktop/copyright"), version).unwrap();
    }

    /// Version 0.9.0 is installed in `app`, beside a file of the user, and 1.0.0 is out.
    async fn setting(works: bool) -> (tempfile::TempDir, Updater, Release) {
        let folder = tempfile::tempdir().unwrap();
        let (app, new) = (folder.path().join("app"), folder.path().join("skyplane-desktop-1.0.0"));
        put_program(&app, "0.9.0", true);
        write(app.join("bin/other"), "mine").unwrap();
        put_program(&new, "1.0.0", works);
        let archive = folder.path().join("archive");
        let packed =
            Command::new("tar").arg("czf").arg(&archive).arg("-C").arg(folder.path()).arg("skyplane-desktop-1.0.0").status();
        assert!(packed.unwrap().success());
        let archive = std::fs::read(archive).unwrap();
        let sha256: String = Sha256::digest(&archive).iter().map(|byte| format!("{byte:02x}")).collect();
        let files = server(vec![("/package", archive.clone())]);
        let releases = serde_json::json!([{
            "tag_name": "v1.0.0", "draft": false, "prerelease": false,
            "assets": [{
                "name": "skyplane-desktop-1.0.0-linux-x86_64.tar.gz", "browser_download_url": format!("{files}/package"),
                "size": archive.len(), "digest": format!("sha256:{sha256}"),
            }],
        }]);
        let feed = server(vec![("/releases", releases.to_string().into_bytes())]);
        let installation = Installation::at(app.join("bin/skyplane-desktop"));
        let updater = updater(folder.path(), installation, format!("{feed}/releases"));
        let release = updater.find().await.unwrap().expect("a new version");
        (folder, updater, release)
    }

    fn versions(folder: &Path) -> [String; 3] {
        ["bin/skyplane-desktop", "lib/skyplane-desktop/library", "share/doc/skyplane-desktop/copyright"].map(|file| {
            let text = read_to_string(folder.join("app").join(file)).unwrap();
            if text.contains("1.0.0") { "new".into() } else { "old".into() }
        })
    }

    #[tokio::test]
    async fn a_download_is_installed_at_the_next_start() {
        let (folder, updater, release) = setting(true).await;
        assert!(!updater.install_waiting().await, "nothing has arrived yet");
        updater.download(&release, Box::new(|_| {})).await.unwrap();
        assert_eq!(versions(folder.path()), ["old"; 3]);
        assert!(updater.install_waiting().await);
        assert_eq!(versions(folder.path()), ["new"; 3]);
        assert_eq!(read_to_string(folder.path().join("app/bin/other")).unwrap(), "mine");
        assert_eq!(read_dir(folder.path().join("app")).unwrap().count(), 3, "nothing else is left behind");
        assert!(!updater.install_waiting().await, "once is enough");
        assert!(updater.download(&release, Box::new(|_| panic!("it is here already"))).await.is_ok());
    }

    #[tokio::test]
    async fn a_version_that_does_not_run_here_changes_nothing_and_is_tried_once() {
        let (folder, updater, release) = setting(false).await;
        updater.download(&release, Box::new(|_| {})).await.unwrap();
        assert!(!updater.install_waiting().await);
        assert_eq!(versions(folder.path()), ["old"; 3]);
        assert!(updater.take_waiting().is_none(), "the next start does not try it again");
        let problem = updater.install(&release.version).await.unwrap_err();
        assert!(problem.contains("no such library"), "the user can still try it and sees why: {problem}");
    }

    #[tokio::test]
    async fn a_download_with_another_checksum_is_not_kept() {
        let (_folder, updater, mut release) = setting(true).await;
        release.package.as_mut().unwrap().sha256 = "00".repeat(32);
        assert!(updater.download(&release, Box::new(|_| {})).await.is_err());
        assert!(updater.install(&release.version).await.is_err() && !updater.install_waiting().await);
    }

    #[tokio::test]
    async fn a_release_that_was_taken_back_is_not_installed() {
        let (_folder, mut updater, release) = setting(true).await;
        updater.download(&release, Box::new(|_| {})).await.unwrap();
        updater.releases = format!("{}/releases", server(vec![("/releases", b"[]".to_vec())]));
        assert!(updater.find().await.unwrap().is_none());
        assert!(!updater.install_waiting().await);
    }

    #[tokio::test]
    async fn a_release_that_was_taken_back_goes_even_if_a_lower_one_is_out() {
        let (folder, updater, _) = setting(true).await;
        let taken_back = folder.path().join("updates/2.0.0");
        create_dir_all(&taken_back).unwrap();
        write(taken_back.join("skyplane-desktop-2.0.0-linux-x86_64.tar.gz"), "").unwrap();
        assert_eq!(updater.find().await.unwrap().unwrap().version, Version::new(1, 0, 0));
        assert!(!taken_back.exists());
    }

    #[tokio::test]
    async fn a_download_stays_until_a_newer_one_is_there() {
        let (_folder, updater, release) = setting(true).await;
        updater.download(&release, Box::new(|_| {})).await.unwrap();
        let mut newer = Release { version: Version::new(2, 0, 0), ..release.clone() };
        newer.package.as_mut().unwrap().sha256 = "00".repeat(32);
        assert!(updater.download(&newer, Box::new(|_| {})).await.is_err());
        assert!(updater.downloaded(&release.version).is_some());
    }

    #[tokio::test]
    async fn an_old_download_is_not_installed() {
        let (folder, updater, _) = setting(true).await;
        let old = folder.path().join("updates/0.8.0");
        create_dir_all(&old).unwrap();
        write(old.join("skyplane-desktop-0.8.0-linux-x86_64.tar.gz"), "").unwrap();
        assert!(!updater.install_waiting().await);
        assert!(!old.exists());
    }
}

#[cfg(unix)]
#[test]
fn a_swap_that_fails_half_way_is_taken_back() {
    let folder = tempfile::tempdir().unwrap();
    let path = |name: &str| folder.path().join(name);
    for (name, text) in [("old program", "old"), ("old library", "old"), ("new program", "new")] {
        std::fs::write(path(name), text).unwrap();
    }
    std::fs::create_dir(path("aside")).unwrap();
    let pairs = [(path("new program"), path("old program")), (path("missing"), path("old library"))];
    assert!(swap::swap(&pairs, &path("aside")).is_err());
    let read = |name| std::fs::read_to_string(path(name)).unwrap();
    assert_eq!((read("old program"), read("old library")), ("old".into(), "old".into()));
}
