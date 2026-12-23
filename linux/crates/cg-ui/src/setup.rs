//! What the setup and the settings show, and what the user can change there.

use crate::placement::Position;
use cg_core::memory::{MemoryScope, Note};
use cg_core::onboarding::DetectedAgent;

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
    pub notes: Vec<Note>,
    /// Why the last note was not saved.
    pub note_problem: Option<String>,
    /// The deleted notes, the latest first, while they can still come back.
    pub forgotten: Vec<Note>,
    /// Global shortcuts, as the desktop shows them. Empty if it granted none.
    pub shortcuts: Vec<Shortcut>,
    pub position: Position,
    /// The name of the screen the user wants the bar on. `None` leaves it to Skyplane.
    pub screen: Option<String>,
    /// The resting bar shows only its mark until the pointer is over it.
    pub minimal: bool,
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
    pub name: &'static str,
    pub short_name: &'static str,
    pub badge: &'static str,
    pub size: &'static str,
    pub installed: bool,
    pub chosen: bool,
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
    /// What it does, such as "Voice".
    pub name: &'static str,
    /// The keys, as the desktop writes them.
    pub keys: String,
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
    /// Downloads the chosen voice model.
    Download,
    CancelDownload,
    MoveBar(Position),
    /// Puts the bar on the screen with this name, or on the one Skyplane picks.
    UseScreen(Option<String>),
    /// Turns minimal mode on or off.
    UseMinimal(bool),
    Remember {
        kind: NoteKind,
        name: String,
        text: String,
    },
    Forget(String),
    ForgetAll(NoteKind),
    /// Brings back the notes that were deleted last.
    RestoreNotes,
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
}

impl NoteKind {
    pub const ALL: [Self; 3] = [Self::Preference, Self::General, Self::Task];

    pub fn holds(self, note: &Note) -> bool {
        match self {
            Self::Preference => note.scope == MemoryScope::Preference,
            Self::General => note.scope == MemoryScope::Global,
            Self::Task => matches!(note.scope, MemoryScope::Task(_)),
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

    pub fn has_voice(&self) -> bool {
        self.voice().is_some_and(|voice| voice.installed)
    }
}
