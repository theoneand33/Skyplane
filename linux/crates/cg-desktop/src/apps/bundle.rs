//! Finds the applications of macOS, which are folders called bundles.

use super::{AppIndex, Application};
use objc2::rc::autoreleasepool;
use objc2_foundation::{NSBundle, NSFileManager, NSString};
use std::path::{Path, PathBuf};

/// Skyplane does not control itself.
const OWN_ID: &str = "io.github.theoneand33.skyplane-desktop";

impl AppIndex {
    /// Reads the bundles in `folders` and the folders below them.
    pub fn read(folders: &[PathBuf]) -> Self {
        let bundles = folders.iter().flat_map(|folder| bundles(folder));
        Self::new(bundles.filter_map(|path| application(&path)).filter(|app| app.id != OWN_ID))
    }
}

/// The bundles at or below `path`. Those within another one belong to it.
fn bundles(path: &Path) -> Vec<PathBuf> {
    const DEEPEST: usize = 3;
    let (mut found, mut level) = (Vec::new(), vec![path.to_owned()]);
    for _ in 0..DEEPEST {
        let mut next = Vec::new();
        for path in level {
            if path.extension().is_some_and(|extension| extension == "app") {
                found.push(path);
            } else {
                next.extend(std::fs::read_dir(path).into_iter().flatten().flatten().map(|entry| entry.path()));
            }
        }
        next.retain(|path| path.is_dir());
        level = next;
    }
    found
}

fn application(path: &Path) -> Option<Application> {
    autoreleasepool(|_| {
        let place = NSString::from_str(path.to_str()?);
        let bundle = NSBundle::bundleWithPath(&place)?;
        let shown = NSFileManager::defaultManager().displayNameAtPath(&place).to_string();
        let from_info = |key| {
            let name = bundle.objectForInfoDictionaryKey(&NSString::from_str(key))?;
            Some(name.downcast::<NSString>().ok()?.to_string())
        };
        let file = path.file_stem().and_then(|name| name.to_str()).map(str::to_owned);
        let mut names = Vec::new();
        for name in [Some(shown), file, from_info("CFBundleDisplayName"), from_info("CFBundleName")].into_iter().flatten() {
            // Finder shows the ending if the user has asked it to.
            let name = name.strip_suffix(".app").unwrap_or(&name).to_owned();
            if !name.is_empty() && !names.contains(&name) {
                names.push(name);
            }
        }
        let command = ["/usr/bin/open".into(), "-a".into(), path.to_str()?.into()].into();
        (!names.is_empty()).then_some(Application {
            id: bundle.bundleIdentifier()?.to_string(),
            names,
            command,
            window_class: None,
        })
    })
}
