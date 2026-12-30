//! The interfaces through which the assistant reaches the model, the screen, the desktop and the
//! microphone.
//!
//! Every call that can take long receives a [`CancellationToken`]. An implementation must return
//! promptly once it is cancelled, and must first undo any input state it created (a pressed button,
//! a held modifier).

use crate::capabilities::{ProviderCapabilities, ProviderHealth};
use crate::desktop_control::DesktopControl;
use crate::models::{ActionOutcome, DesktopAction, ModelDecision, Point2D, ScreenAnnotation, ScreenFrame, TurnContext};
use crate::vad::VadEvent;
use async_trait::async_trait;
use std::sync::Arc;
use std::time::SystemTime;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// A part of a decision that is already complete while the rest still streams in.
#[derive(Debug, Clone)]
pub enum DecisionChunk {
    Action {
        action: DesktopAction,
        index: usize,
    },
    /// Where the first action will click. The click itself follows, with its reason.
    Aim(DesktopAction),
    /// The text of a `typeText` action, as much of it as was written. The action itself follows with all of it.
    Text {
        text: String,
        index: usize,
    },
    Annotation(ScreenAnnotation),
    StatusLabel(String),
}

/// Receives chunks in order. It never blocks.
pub type ChunkHandler<'a> = &'a (dyn Fn(DecisionChunk) + Send + Sync);

#[derive(Debug, Clone, thiserror::Error)]
pub enum ProviderError {
    #[error("Cancelled")]
    Cancelled,
    /// A message written by Skyplane, free of credentials, that is shown to the user as it is.
    #[error("{0}")]
    UserFacing(String),
    #[error("{0}")]
    Other(String),
}

#[async_trait]
pub trait ModelProvider: Send + Sync {
    fn capabilities(&self) -> ProviderCapabilities;
    async fn health_check(&self) -> ProviderHealth;
    /// Decides the next step. Providers that stream report finished parts through `on_chunk`.
    async fn decide(
        &self,
        context: &TurnContext,
        on_chunk: ChunkHandler<'_>,
        cancel: &CancellationToken,
    ) -> Result<ModelDecision, ProviderError>;
    /// Prepares a connection or process so the first decision is quick.
    async fn warm_up(&self) {}
    async fn shutdown(&self) {}
}

#[derive(Debug, Clone, thiserror::Error)]
#[error("{0}")]
pub struct CaptureError(pub String);

/// The text field that has the keyboard, and whether a text would replace all that is in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    /// The window in front, by the desktop's own id.
    pub window: String,
    /// See [`Field::id`](crate::models::Field::id).
    pub field: String,
    /// Whether all of its text is selected. Never for an empty field.
    pub is_whole: bool,
}

#[async_trait]
pub trait ScreenCapture: Send + Sync {
    /// The most recent frame of the running stream.
    async fn latest_frame(&self) -> Result<ScreenFrame, CaptureError>;
    /// A frame captured after this call.
    async fn fresh_frame(&self) -> Result<ScreenFrame, CaptureError>;
    /// What is selected now, much quicker than a frame. `None` if the application or the desktop does not tell.
    async fn selection(&self) -> Option<Selection> {
        None
    }
}

/// The screen as it goes on, for a model that watches it. What must stay private is refused here as everywhere.
#[derive(Clone)]
pub struct LiveScreen(pub Arc<dyn ScreenCapture>);

impl std::fmt::Debug for LiveScreen {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("LiveScreen")
    }
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum DesktopError {
    #[error("Cancelled")]
    Cancelled,
    #[error("{0}")]
    Failed(String),
}

/// What a name that the user said means among the installed applications.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Installed {
    /// The application's own name, which opens it.
    One(String),
    /// Several could be meant, or one only perhaps.
    Unclear,
    /// Nothing here is called anything like it.
    None,
}

/// How to undo that something was opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WayBack {
    /// The window that was in front, by the desktop's own id.
    pub window: String,
    /// The name or the address that was opened.
    pub opened: String,
}

/// A file in the user's folder for downloads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Download {
    pub name: String,
    pub bytes: u64,
    /// When it was written to last.
    pub changed: SystemTime,
    /// Whether its name is one that programs give to a file until they have all of it.
    pub is_partial: bool,
}

#[async_trait]
pub trait DesktopExecutor: Send + Sync {
    async fn execute(
        &self,
        action: &DesktopAction,
        frame: &ScreenFrame,
        cancel: &CancellationToken,
    ) -> Result<ActionOutcome, DesktopError>;

    async fn release_all_held_inputs(&self);

    /// Which application the user means by `name`. An executor that does not know them is never certain.
    async fn installed(&self, _name: &str) -> Installed {
        Installed::Unclear
    }

    /// Whether it is certain what `control` would change now, and that this desktop can do it.
    async fn can(&self, _control: DesktopControl) -> bool {
        false
    }

    /// What is in the folder for downloads, because a download goes on while its window is covered.
    async fn downloads(&self) -> Vec<Download> {
        Vec::new()
    }

    /// The way back from `action`, which is about to open something. `None` if [`Self::go_back`] could not
    /// undo it; then it has to wait until it is certain that the user wants it.
    async fn way_back(&self, _action: &DesktopAction) -> Option<WayBack> {
        None
    }

    /// Brings the window that was in front back to the front, also if what was opened takes that place only
    /// later. What was opened stays open. Changes nothing if the user is somewhere else by now.
    async fn go_back(&self, _way: &WayBack) {}

    /// Where the pointer is, if the desktop tells.
    fn pointer(&self) -> Option<Point2D> {
        None
    }

    /// Moves the real pointer to where `action` will act and returns once it is there. Returns
    /// `false` when it moves no pointer ahead of the action, as for a curved stroke, which places the
    /// pointer itself.
    async fn prepare_pointer(
        &self,
        _action: &DesktopAction,
        _frame: &ScreenFrame,
        _cancel: &CancellationToken,
    ) -> Result<bool, DesktopError> {
        Ok(false)
    }

    /// Types a text that is still being written, piece by piece, until the sender is gone. Returns how
    /// many characters were typed, however it ended. An executor that cannot do this types nothing.
    async fn type_pieces(
        &self,
        _pieces: Pieces,
        _frame: &ScreenFrame,
        _cancel: &CancellationToken,
    ) -> (usize, Result<(), DesktopError>) {
        (0, Ok(()))
    }

    /// Gives `text` to the field that has the keyboard on `frame`, in place of all that is in it and without the keyboard.
    /// Returns all that was in it, once the field told that it holds just `text`. If it does not, nobody knows what is in
    /// it. The same call can give back what it returned. With `only_over`, nothing happens unless the field holds just that.
    async fn replace_text(&self, _text: &str, _only_over: Option<&str>, _frame: &ScreenFrame) -> Option<String> {
        None
    }

    /// Whether some applications go a shorter way for a scroll than it says, so that the rest has to follow.
    fn scrolls_short(&self) -> bool {
        false
    }

    /// The emoji of a text that typing leaves out, because no key types them on this desktop.
    fn left_out(&self, _text: &str) -> String {
        String::new()
    }
}

/// The parts of a text in order, each of them judged already.
pub type Pieces = mpsc::UnboundedReceiver<String>;

/// What the microphone reports.
#[derive(Debug, Clone, PartialEq)]
pub enum VoiceEvent {
    /// The loudness, from 0 to 1.
    Level(f32),
    Speech(VadEvent),
    /// The sound system went away. Nothing more will be heard.
    Lost,
}

/// A failure of the microphone or of speech recognition, in words for the user.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{0}")]
pub struct VoiceError(pub String);

#[async_trait]
pub trait Voice: Send + Sync {
    /// Why speech cannot be turned into text, as far as that is known at once.
    fn problem(&self) -> Option<VoiceError>;
    /// Whether it is known to work. Until that is known there may be no problem to name either.
    fn is_ready(&self) -> bool {
        self.problem().is_none()
    }
    /// Whether a sentence may be transcribed before it is complete, and then again. Some charge for each time.
    fn takes_unfinished(&self) -> bool;
    async fn listen(&self) -> Result<mpsc::UnboundedReceiver<VoiceEvent>, VoiceError>;
    /// Closes the microphone. The channel of [`Voice::listen`] then ends, after everything that was heard
    /// until now, and transcriptions go on.
    fn stop_listening(&self);
    /// Ends the current utterance without waiting for silence. False if nothing was being said. The
    /// utterance itself is reported like any other, perhaps after this returns.
    async fn finish_utterance(&self) -> bool;
    /// What was said until the current pause is all of an instruction, so less silence is enough to end the
    /// utterance.
    fn expect_end(&self);
    /// While the assistant is busy only clear speech counts, so noise does not interrupt it.
    fn set_assistant_busy(&self, busy: bool);
    async fn transcribe(&self, samples: Arc<[f32]>, cancel: &CancellationToken) -> Result<String, VoiceError>;
}

/// The desktop did not share the screen, in words for the user.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{0}")]
pub struct SharingError(pub String);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SharingEvent {
    /// The user moved the pointer while Skyplane was using it.
    UserTookOver,
    /// The user ended sharing in the desktop's own controls, or the desktop did.
    Ended,
}

/// Access to the screen, the pointer and the keyboard. The desktop grants all three together.
#[async_trait]
pub trait Sharing: Send + Sync {
    /// Returns once the user has agreed, which may take as long as they like.
    async fn start(&self) -> Result<(), SharingError>;
    async fn stop(&self);
    /// The next thing that happens while sharing.
    async fn event(&self) -> SharingEvent;
}
