use super::{StartError, spawn};
use crate::apps::AppIndex;
use objc2::rc::autoreleasepool;
use objc2_app_kit::NSWorkspace;
use objc2_foundation::{NSBundle, NSProcessInfo, NSString, NSURL};
use std::env::home_dir;
use std::path::PathBuf;
use std::process::Stdio;
use tokio::process::Command;

/// Opens an address with the application for it.
pub fn open(address: &str) -> Result<(), StartError> {
    spawn(&["/usr/bin/open".into(), address.into()])
}

const FOLDERS: &[&str] = &[
    "/Applications",
    "/System/Applications",
    // Safari
    "/System/Cryptexes/App/System/Applications",
    "/System/Library/CoreServices/Finder.app",
    "/System/Library/CoreServices/Applications",
];

pub fn installed() -> AppIndex {
    let own = home_dir().map(|home| home.join("Applications"));
    AppIndex::read(&own.into_iter().chain(FOLDERS.iter().map(PathBuf::from)).collect::<Vec<_>>())
}

/// The identifier of the default browser.
pub async fn browser() -> Option<String> {
    autoreleasepool(|_| {
        let address = NSURL::URLWithString(&NSString::from_str("https://example.com"))?;
        let place = NSWorkspace::sharedWorkspace().URLForApplicationToOpenURL(&address)?;
        Some(NSBundle::bundleWithURL(&place)?.bundleIdentifier()?.to_string())
    })
}

pub fn desktop() -> Option<String> {
    let version = NSProcessInfo::processInfo().operatingSystemVersion();
    Some(format!("macOS {}.{}", version.majorVersion, version.minorVersion))
}

pub async fn notify(title: &str, message: &str) -> Result<(), StartError> {
    // The texts come from the model, so they are arguments and not a part of the script.
    let script = "on run texts\ndisplay notification (item 2 of texts) with title (item 1 of texts)\nend run";
    let mut command = Command::new("/usr/bin/osascript");
    command.args(["-e", script, "--", title, message]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    match command.status().await {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(StartError(format!("The notification was not shown: {status}"))),
        Err(error) => Err(StartError(format!("The notification was not shown: {error}"))),
    }
}
