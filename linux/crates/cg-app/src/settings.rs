//! What the user has chosen, in a file that only they can read.

use cg_core::private_files::create_folder;
use cg_desktop::paused::PausedApp;
use cg_ui::placement::Position;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{read, rename};
use std::io::{ErrorKind, Write};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub agent: Option<Agent>,
    /// The command line of an agent the user added.
    pub custom_agent: Option<String>,
    /// The voice model, the speech service or Superwhisper, by its id.
    pub voice: Option<String>,
    /// The models the user has chosen at speech services, by the id of the service.
    pub voice_models: BTreeMap<String, String>,
    /// The address of the user's own speech server.
    pub voice_address: Option<String>,
    /// The keys the user has chosen for global shortcuts, by the id of the shortcut.
    pub shortcuts: BTreeMap<String, String>,
    pub position: Position,
    /// The name of the screen the bar is on. `None` leaves it to Skyplane.
    pub screen: Option<String>,
    /// Whether the resting bar shows only its mark.
    pub minimal: bool,
    /// The instructions the user has pinned.
    pub pinned: Vec<String>,
    /// The applications that Skyplane neither looks at nor controls.
    pub paused_apps: Vec<PausedApp>,
    /// Whether to share the screen without asking inside Skyplane.
    pub remembers_sharing: bool,
    /// Whether to put what the user says into the text field instead of carrying it out.
    pub reviews_speech: bool,
    /// Lets the desktop share the screen again without asking.
    pub restore_token: Option<String>,
    /// Whether to look for new versions, and install them if that needs nobody.
    pub automatic_updates: bool,
    /// The version that the user got a notification about.
    pub announced_update: Option<String>,
    /// Whether the user has been through the first-run setup.
    pub is_set_up: bool,
}

/// The provider in use and its model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Agent {
    pub id: String,
    pub model: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            agent: None,
            custom_agent: None,
            voice: None,
            voice_models: BTreeMap::new(),
            voice_address: None,
            shortcuts: BTreeMap::new(),
            position: Position::default(),
            screen: None,
            minimal: false,
            pinned: Vec::new(),
            paused_apps: Vec::new(),
            // The desktop itself still asks the first time, and where it does not, the setup says so.
            remembers_sharing: true,
            reviews_speech: false,
            restore_token: None,
            automatic_updates: true,
            announced_update: None,
            is_set_up: false,
        }
    }
}

pub struct SettingsFile {
    path: PathBuf,
    settings: Mutex<Settings>,
}

impl SettingsFile {
    /// Starts with the defaults if there is no file, or none that can be read. The next change replaces the
    /// file, so one that is not understood stays beside it.
    pub fn open(path: PathBuf) -> Self {
        let settings = match read(&path) {
            Ok(text) => serde_json::from_slice(&text).map_err(|error| {
                let kept = path.with_extension("json.broken");
                match rename(&path, &kept) {
                    Ok(()) => format!("{error}. The file is now {}", kept.display()),
                    Err(_) => error.to_string(),
                }
            }),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Settings::default()),
            Err(error) => Err(error.to_string()),
        };
        let settings = settings.unwrap_or_else(|error| {
            eprintln!("The settings in {} cannot be read: {error}", path.display());
            Settings::default()
        });
        Self { path, settings: Mutex::new(settings) }
    }

    pub fn get(&self) -> Settings {
        self.lock().clone()
    }

    pub fn change(&self, change: impl FnOnce(&mut Settings)) {
        let mut settings = self.lock();
        change(&mut settings);
        // They still count until the program ends.
        if let Err(error) = self.save(&settings) {
            eprintln!("The settings cannot be saved in {}: {error}", self.path.display());
        }
    }

    /// Replaces the file as a whole, so that it is never half written.
    fn save(&self, settings: &Settings) -> std::io::Result<()> {
        let folder = self.path.parent().ok_or(ErrorKind::InvalidInput)?;
        create_folder(folder)?;
        // Temporary files are readable by their owner only.
        let mut file = tempfile::NamedTempFile::new_in(folder)?;
        file.write_all(&serde_json::to_vec_pretty(settings)?)?;
        file.as_file().sync_all()?;
        file.persist(&self.path)?;
        Ok(())
    }

    fn lock(&self) -> MutexGuard<'_, Settings> {
        self.settings.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_outlast_the_program_and_are_private() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("skyplane-desktop/settings.json");
        let file = SettingsFile::open(path.clone());
        assert!(file.get().agent.is_none() && file.get().remembers_sharing);
        let agent = Agent { id: "claude-subscription".into(), model: "sonnet".into() };
        file.change(|settings| settings.agent = Some(agent.clone()));
        file.change(|settings| settings.position = Position::Custom { x: 0.25, y: 1.0 });
        // On Windows only the user has access to the folder for their data.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        }
        let settings = SettingsFile::open(path).get();
        assert_eq!((settings.agent, settings.position), (Some(agent), Position::Custom { x: 0.25, y: 1.0 }));
    }

    #[test]
    fn missing_entries_and_broken_files_give_the_defaults() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("settings.json");
        std::fs::write(&path, r#"{"voice": "small", "from_a_later_version": 1}"#).unwrap();
        let settings = SettingsFile::open(path.clone()).get();
        assert_eq!((settings.voice.as_deref(), settings.remembers_sharing), (Some("small"), true));
        std::fs::write(&path, "{").unwrap();
        let file = SettingsFile::open(path.clone());
        assert!(file.get().voice.is_none());
        file.change(|settings| settings.minimal = true);
        assert!(SettingsFile::open(path).get().minimal);
        let kept = std::fs::read_to_string(folder.path().join("settings.json.broken")).unwrap();
        assert_eq!(kept, "{", "the user can still repair it");
    }
}
