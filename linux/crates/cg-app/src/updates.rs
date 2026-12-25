//! New versions of Skyplane, from its releases on GitHub.
//!
//! A download is put in place only if it has the checksum that GitHub names for it. It waits in a folder with its
//! version as the name, so one that has arrived is still known after a restart.

mod installation;
#[cfg(unix)]
mod swap;

use crate::folders;
use async_trait::async_trait;
use cg_speech::download::download;
use cg_speech::models::Source;
use installation::Installation;
use semver::Version;
use serde::Deserialize;
use std::fs::{File, read_dir, remove_dir_all};
use std::io;
use std::path::PathBuf;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

const RELEASES: &str = "https://api.github.com/repos/theoneand33/Skyplane/releases?per_page=30";
const ANSWER_LIMIT: Duration = Duration::from_secs(30);
/// Lies beside a download whose installation was tried at a start.
const TRIED: &str = "tried";

pub type Progress = Box<dyn Fn(f32) + Send + Sync>;

/// How a new version gets onto this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    /// Skyplane can do it at its start, without the user.
    ByItself,
    /// The user has to be there for it, which only macOS needs. The text says why.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Asking(&'static str),
    /// Only the one who installed this copy can.
    ByHand,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    /// `None` if the user has to update by hand.
    package: Option<Package>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Package {
    name: String,
    url: String,
    bytes: u64,
    sha256: String,
}

/// What the setup needs of the updates.
#[async_trait]
pub trait Updates: Send + Sync {
    fn way(&self) -> Way;
    /// The newest version, if it is newer than this one.
    async fn find(&self) -> Result<Option<Release>, String>;
    /// Downloads it, unless it is here already.
    async fn download(&self, release: &Release, progress: Progress) -> Result<(), String>;
    /// Puts the downloaded version in place. This one has to end then, and [`Updater::start`] starts the new one.
    async fn install(&self, version: &Version) -> Result<(), String>;
}

pub struct Updater {
    installation: Installation,
    current: Version,
    folder: PathBuf,
    releases: String,
    client: reqwest::Client,
}

impl Updater {
    pub fn new() -> Result<Self, crate::Failure> {
        // GitHub answers only those who say who they are.
        let client = reqwest::Client::builder().user_agent("skyplane-desktop").timeout(ANSWER_LIMIT).build()?;
        Ok(Self {
            installation: Installation::find(),
            current: Version::parse(env!("CARGO_PKG_VERSION"))?,
            folder: folders::updates(),
            releases: RELEASES.into(),
            client,
        })
    }

    /// Installs what an earlier run has downloaded, if that needs nobody. True if [`Self::start`] has to follow.
    pub async fn install_waiting(&self) -> bool {
        let Some(package) = self.take_waiting() else { return false };
        match self.installation.install(&package).await {
            Ok(()) => true,
            Err(problem) => {
                eprintln!("The new version cannot be installed: {problem}");
                false
            }
        }
    }

    /// Starts the version that was installed, in the place of this one.
    pub fn start(&self) -> io::Result<()> {
        self.installation.start()
    }

    /// Each download gets one try at the start: if its installation went wrong again and again, Skyplane would never
    /// start. It stays, so that the user can try it and see the problem.
    fn take_waiting(&self) -> Option<PathBuf> {
        self.remove(|name| Version::parse(name).is_ok_and(|version| version > self.current));
        if self.installation.way() != Way::ByItself {
            return None;
        }
        let versions = read_dir(&self.folder).ok()?.flatten();
        let versions = versions.filter_map(|entry| Version::parse(entry.file_name().to_str()?).ok());
        let versions = versions.filter(|version| self.downloaded(version).is_some());
        let package = self.downloaded(&versions.max()?)?;
        // Fails if the file is there already.
        File::create_new(package.with_file_name(TRIED)).ok()?;
        Some(package)
    }

    fn package(&self, version: &Version) -> Option<PathBuf> {
        Some(self.folder.join(version.to_string()).join(self.installation.package(version)?))
    }

    /// Only a whole download with the right checksum has its final name.
    fn downloaded(&self, version: &Version) -> Option<PathBuf> {
        self.package(version).filter(|package| package.is_file())
    }

    /// Removes the downloads whose folders `keeps` does not want.
    fn remove(&self, keeps: impl Fn(&str) -> bool) {
        for entry in read_dir(&self.folder).into_iter().flatten().flatten() {
            if !entry.file_name().to_str().is_some_and(&keeps)
                && let Err(error) = remove_dir_all(entry.path())
            {
                // On Windows the setup program may still be running. The next start tries again.
                eprintln!("An old download stays in {}: {error}", entry.path().display());
            }
        }
    }
}

#[async_trait]
impl Updates for Updater {
    fn way(&self) -> Way {
        self.installation.way()
    }

    async fn find(&self) -> Result<Option<Release>, String> {
        let unreachable = |error: reqwest::Error| format!("GitHub could not be asked for updates: {}", error.without_url());
        let response = self.client.get(&self.releases).send().await.map_err(unreachable)?;
        let answer = response.error_for_status().map_err(unreachable)?.bytes().await.map_err(unreachable)?;
        let releases = serde_json::from_slice(&answer).map_err(|_| "GitHub gave an answer that Skyplane does not understand.")?;
        let newest = newest(releases, &self.current, |version| self.installation.package(version));
        // A release that was taken back must not be installed at the next start.
        let is_out = |version: Version| newest.as_ref().is_some_and(|newest| version <= newest.version);
        self.remove(|name| Version::parse(name).is_ok_and(is_out));
        Ok(newest)
    }

    async fn download(&self, release: &Release, progress: Progress) -> Result<(), String> {
        let (Some(package), Some(path)) = (&release.package, self.package(&release.version)) else {
            return Err("There is no download for this installation.".into());
        };
        if path.is_file() {
            return Ok(());
        }
        let source = Source { url: &package.url, bytes: package.bytes, sha256: &package.sha256 };
        let report = move |share: f64| progress(share as f32);
        download(&source, &path, &CancellationToken::new(), report).await.map_err(|error| error.to_string())?;
        self.remove(|name| name == release.version.to_string());
        Ok(())
    }

    async fn install(&self, version: &Version) -> Result<(), String> {
        let package = self.downloaded(version).ok_or("The download is gone. Check for updates again.")?;
        self.installation.install(&package).await
    }
}

#[derive(Deserialize)]
struct Published {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    size: u64,
    /// GitHub computes it. Old files have none.
    digest: Option<String>,
}

/// The newest release after `current` that has the package for this installation: those for the other systems may
/// come later, or not at all. `package` gives its name, or `None` if any release counts.
fn newest(releases: Vec<Published>, current: &Version, package: impl Fn(&Version) -> Option<String>) -> Option<Release> {
    let stable = releases.into_iter().filter(|release| !release.draft && !release.prerelease);
    let usable = stable.filter_map(|release| {
        let number = release.tag_name.strip_prefix("linux-").unwrap_or(&release.tag_name).strip_prefix('v')?;
        let version = Version::parse(number).ok().filter(|version| version.pre.is_empty() && version > current)?;
        let Some(name) = package(&version) else { return Some(Release { version, package: None }) };
        let asset = release.assets.into_iter().find(|asset| asset.name == name)?;
        let sha256 = asset.digest?.strip_prefix("sha256:")?.to_owned();
        let package = Package { name, url: asset.browser_download_url, bytes: asset.size, sha256 };
        Some(Release { version, package: Some(package) })
    });
    usable.max_by(|one, other| one.version.cmp(&other.version))
}

#[cfg(test)]
impl Release {
    /// One that has to be installed by hand.
    pub fn of(version: &str) -> Self {
        Self { version: Version::parse(version).unwrap(), package: None }
    }
}

#[cfg(test)]
mod tests;
