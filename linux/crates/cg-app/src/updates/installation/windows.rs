use crate::updates::Way;
use semver::Version;
use std::env::current_exe;
use std::path::Path;
use std::process::Stdio;
use tokio::process::Command;

pub struct Installation {
    /// Whether the setup program has put it here.
    is_set_up: bool,
}

impl Installation {
    pub fn find() -> Self {
        let removal = current_exe().ok().map(|program| program.with_file_name("unins000.exe"));
        Self { is_set_up: removal.is_some_and(|program| program.exists()) }
    }

    pub fn way(&self) -> Way {
        if self.is_set_up { Way::ByItself } else { Way::ByHand }
    }

    pub fn package(&self, version: &Version) -> Option<String> {
        self.is_set_up.then(|| format!("skyplane-desktop-{version}-windows-x86_64-setup.exe"))
    }

    /// The setup program ends this version when it replaces it, and `/start=1` lets it start the new one. So if it
    /// ends first, it has replaced nothing.
    pub async fn install(&self, package: &Path) -> Result<(), String> {
        let arguments = ["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/CURRENTUSER", "/start=1"];
        let null = Stdio::null;
        let started = Command::new(package).args(arguments).stdin(null()).stdout(null()).stderr(null()).spawn();
        let mut setup = started.map_err(|error| format!("The setup program does not start: {error}"))?;
        let ended = setup.wait().await.map_err(|error| error.to_string())?;
        if ended.success() { Ok(()) } else { Err(format!("The setup program ended with {ended}.")) }
    }

    /// The setup program does it.
    pub fn start(&self) -> std::io::Result<()> {
        Ok(())
    }
}
