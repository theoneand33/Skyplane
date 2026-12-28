//! What the setup and the settings show, and what the user can change there.

use crate::placement::Position;
use cg_core::hotkey::Hotkey;
use cg_core::memory::{LogEntry, MemoryScope, Note};
use cg_core::onboarding::DetectedAgent;

/// More would leave too little of a small screen for the text field.
pub const MOST_PINNED: usize = 6;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct SetupView {
    /// Every model provider, subscriptions first.
    pub agents: Vec<Agent>,
    /// Agents that are signed in on this computer. `None` until they have been checked.
    pub detected: Option<Vec<DetectedAgent>>,
    /// The provider whose sign-in or key is being checked.
    pub connecting: Option<String>,
    /// How connecting went, or what the user has to do for it.
    pub message: Option<String>,
    pub voices: Vec<VoiceChoice>,
    pub download: Download,
    /// Whether the chosen speech service is being checked.
    pub voice_connecting: bool,
    /// Why the chosen speech service cannot be used.
    pub voice_problem: Option<String>,
    pub notes: Vec<Note>,
    /// Why the last note was not saved.
    pub note_problem: Option<String>,
    /// The deleted notes, the latest first, while they can still come back.
    pub forgotten: Vec<Note>,
    /// What was heard and done, the latest first. Empty while its page is closed.
    pub history: Vec<LogEntry>,
    /// Why the history could not be read or deleted.
    pub history_problem: Option<String>,
    /// Global shortcuts. Empty if the desktop granted none.
    pub shortcuts: Vec<Shortcut>,
    /// Why the user's new keys were not taken.
    pub shortcut_problem: Option<String>,
    pub position: Position,
    /// The name of the screen the user wants the bar on. `None` leaves it to Skyplane.
    pub screen: Option<String>,
    /// The resting bar shows only its mark until the pointer is over it.
    pub minimal: bool,
    /// Instructions that one click carries out, in the order the user pinned them.
    pub pinned: Vec<String>,
    /// The other installed applications, by name. Empty until they have been found.
    pub apps: Vec<App>,
    /// The applications that Skyplane neither looks at nor controls.
    pub paused_apps: Vec<App>,
    /// Whether to look for new versions without being asked.
    pub automatic_updates: bool,
    /// Whether Skyplane can install a new version at its start, without the user.
    pub installs_updates: bool,
    pub update: Update,
}

/// An application on this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct App {
    pub id: String,
    pub name: String,
}

/// What is known about a new version.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Update {
    #[default]
    Unknown,
    Checking,
    /// There is none.
    Latest,
    /// The user has to install this version by hand.
    Out(String),
    Arriving {
        version: String,
        /// From 0 to 1.
        share: f32,
    },
    /// It is downloaded. `note` is what the user should know before they install it.
    Ready {
        version: String,
        note: Option<&'static str>,
    },
    Installing(String),
    Failed(String),
}

impl Update {
    pub fn is_installing(&self) -> bool {
        matches!(self, Self::Installing(_))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Agent {
    pub id: String,
    pub name: String,
    pub kind: AgentKind,
    pub status: AgentStatus,
    pub models: Vec<String>,
    /// The model in use, or the one it would use.
    pub model: String,
    pub active: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentKind {
    /// A command-line tool with its own sign-in.
    Subscription,
    /// A subscription over an interface that is not meant for Skyplane. Never chosen by itself.
    Unofficial,
    /// An agent the user named by its command line.
    Custom,
    /// A service that takes an API key.
    Key,
    /// A server on the user's network, set by an environment variable.
    Local,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentStatus {
    Checking,
    Ready,
    /// It uses a key from an environment variable, which only the user can remove.
    FromEnvironment,
    SignedOut,
    NotInstalled,
    /// It could not be found out, for example because the agent did not answer in time.
    Unclear,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceChoice {
    pub id: &'static str,
    pub name: String,
    pub kind: VoiceKind,
    /// Whether it is installed or connected.
    pub is_ready: bool,
    pub chosen: bool,
}

/// Who turns speech into text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VoiceKind {
    /// A voice model on this computer.
    Model {
        short_name: &'static str,
        badge: &'static str,
        size: &'static str,
    },
    /// The user's own Superwhisper. `None` until it says whether it is in its cloud mode.
    Superwhisper {
        is_cloud: Option<bool>,
    },
    Service(VoiceService),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceService {
    /// `None` until the user has entered it.
    pub address: Option<String>,
    /// The user's own server: they enter its address, and it may need no key.
    pub is_own: bool,
    pub model: String,
}

impl VoiceKind {
    /// Where the sound goes.
    pub fn destination(&self) -> String {
        match self {
            Self::Model { .. } => "Your speech stays on this computer.".into(),
            Self::Superwhisper { is_cloud } => format!(
                "Your speech goes to Superwhisper, which keeps it in its history. {}",
                match is_cloud {
                    Some(true) => "It is in its cloud mode, so it sends your speech to its servers.",
                    Some(false) => "It is in an offline mode, so your speech stays on this computer.",
                    None => "It does not say whether it is in its cloud mode.",
                }
            ),
            Self::Service(VoiceService { address: Some(address), .. }) => format!("Your speech goes to {address}."),
            Self::Service(_) => "Your speech goes to the address that you enter.".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub enum Download {
    #[default]
    None,
    /// The share that has arrived, from 0 to 1.
    Running(f32),
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shortcut {
    pub key: Hotkey,
    /// What it does, such as "Voice".
    pub name: &'static str,
    /// The keys, as the desktop writes them.
    pub keys: String,
    /// `None` where only the desktop's own settings change them.
    pub choice: Option<KeyChoice>,
}

/// A shortcut whose keys the user can change here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyChoice {
    /// As Rune writes them, such as "ctrl+space".
    pub keys: String,
    /// False if the desktop or another program has them.
    pub is_granted: bool,
}

impl Shortcut {
    /// Whether the keys do something.
    pub fn works(&self) -> bool {
        self.choice.as_ref().is_none_or(|choice| choice.is_granted)
    }
}

/// Has no `Debug`, so that a key cannot end up in a log.
pub enum SetupOrder {
    /// Checks the agents again.
    Refresh,
    UseAgent {
        id: String,
        model: String,
    },
    /// Uses the agent with this command line.
    UseCustomAgent(String),
    SignIn(String),
    CancelConnecting,
    SaveKey {
        id: String,
        key: String,
    },
    RemoveKey(String),
    UseVoice(&'static str),
    /// Uses this model of the chosen speech service. The default one if it is empty.
    UseVoiceModel(String),
    /// Connects the chosen speech service. `address` is only for the user's own server.
    ConnectVoice {
        address: String,
        model: String,
        key: String,
    },
    /// Forgets the key of the chosen speech service, and the address of the user's own server.
    DisconnectVoice,
    /// Downloads the chosen voice model.
    Download,
    CancelDownload,
    MoveBar(Position),
    /// Puts the bar on the screen with this name, or on the one Skyplane picks.
    UseScreen(Option<String>),
    /// Turns minimal mode on or off.
    UseMinimal(bool),
    /// Keeps an instruction in the text field's page, up to [`MOST_PINNED`].
    Pin(String),
    Unpin(String),
    /// Keeps Skyplane out of the installed application with this id.
    PauseApp(String),
    ResumeApp(String),
    /// The user is about to press new keys for a shortcut. The shortcuts do nothing until one of the next two.
    RecordShortcut,
    /// The user pressed no new keys.
    KeepShortcuts,
    /// Uses these keys, as Rune writes them, or the default ones.
    UseShortcut {
        key: Hotkey,
        keys: Option<String>,
    },
    Remember {
        kind: NoteKind,
        name: String,
        text: String,
    },
    Forget(String),
    ForgetAll(NoteKind),
    /// Brings back the notes that were deleted last.
    RestoreNotes,
    /// Deletes all that is in the history.
    ClearHistory,
    UseAutomaticUpdates(bool),
    CheckForUpdates,
    /// Installs the version that was downloaded, and starts it.
    InstallUpdate,
    /// The user has finished the first-run setup.
    Finish,
    /// The keyboard should go back to the application the user was in.
    ReturnFocus,
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteKind {
    Preference,
    General,
    /// About the task at hand.
    Task,
    /// A word that is often misheard. Its text is what it is heard as.
    Word,
    /// Saved by voice or in the text field, never on the page.
    Routine,
}

impl NoteKind {
    pub const ALL: [Self; 5] = [Self::Preference, Self::General, Self::Task, Self::Word, Self::Routine];

    pub fn holds(self, note: &Note) -> bool {
        match self {
            Self::Preference => note.scope == MemoryScope::Preference,
            Self::General => note.scope == MemoryScope::Global,
            Self::Task => matches!(note.scope, MemoryScope::Task(_)),
            Self::Word => note.scope == MemoryScope::Vocabulary,
            Self::Routine => note.scope == MemoryScope::Routine,
        }
    }
}

impl SetupView {
    pub fn active(&self) -> Option<&Agent> {
        self.agents.iter().find(|agent| agent.active)
    }

    /// The name of the model that sees the screen.
    pub fn model(&self) -> &str {
        self.active().map_or("the model", |agent| &agent.model)
    }

    pub fn voice(&self) -> Option<&VoiceChoice> {
        self.voices.iter().find(|voice| voice.chosen)
    }

    pub fn is_same_voice(&self, other: &Self) -> bool {
        self.voice().map(|voice| voice.id) == other.voice().map(|voice| voice.id)
    }

    /// Why something did not work, wherever it is shown.
    pub fn problems(&self) -> [Option<&str>; 5] {
        let download = match &self.download {
            Download::Failed(problem) => Some(problem.as_str()),
            Download::None | Download::Running(_) => None,
        };
        let problems = [&self.note_problem, &self.shortcut_problem, &self.voice_problem, &self.history_problem];
        let [note, shortcut, voice, history] = problems.map(|problem| problem.as_deref());
        [note, shortcut, download, voice, history]
    }

    pub fn has_voice(&self) -> bool {
        self.voice().is_some_and(|voice| voice.is_ready)
    }

    /// Where speech goes with the chosen voice.
    pub fn destination(&self) -> String {
        self.voice().map(|voice| voice.kind.destination()).unwrap_or_default()
    }
}
