//! Who turns speech into text.

use crate::models::VoiceModel;
use crate::transcriber::{SpeechError, Transcriber};
use async_trait::async_trait;
use cg_core::ports::VoiceError;
use std::path::PathBuf;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

/// What the user has to do first, with the place to do it.
pub(crate) fn needs(what: &str) -> VoiceError {
    VoiceError(format!("{what} in Settings → Access, or type instead."))
}

/// Errors are in words for the user. No recognizer hands a clip on to another one.
#[async_trait]
pub trait Recognizer: Send + Sync {
    /// Why it cannot be used, as far as that is known at once.
    fn problem(&self) -> Option<VoiceError>;

    /// Whether it is known to work.
    fn is_ready(&self) -> bool {
        self.problem().is_none()
    }

    /// Finds out whether it can be used, which may take a question to the user.
    async fn check(&self) -> Result<(), VoiceError> {
        self.problem().map_or(Ok(()), Err)
    }

    /// Gets ready for the first clip. If that fails, the clip reports why.
    async fn prepare(&self);

    /// Whether it may get the same sentence several times while it is still being spoken.
    fn takes_unfinished(&self) -> bool;

    /// The text spoken in 16 kHz mono audio.
    async fn transcribe(&self, samples: Arc<[f32]>, cancel: &CancellationToken) -> Result<String, VoiceError>;
}

/// A voice model on this computer.
pub struct Local {
    folder: PathBuf,
    model: &'static VoiceModel,
    transcriber: Transcriber,
}

impl Local {
    /// `folder` is where the voice models are.
    pub fn new(folder: PathBuf, model: &'static VoiceModel) -> Self {
        Self { transcriber: Transcriber::new(folder.clone(), model), folder, model }
    }
}

impl From<SpeechError> for VoiceError {
    fn from(error: SpeechError) -> Self {
        Self(error.to_string())
    }
}

#[async_trait]
impl Recognizer for Local {
    fn problem(&self) -> Option<VoiceError> {
        (!self.model.is_installed(&self.folder)).then(|| needs("Voice model missing. Get one"))
    }

    async fn prepare(&self) {
        let _ = self.transcriber.prepare().await;
    }

    fn takes_unfinished(&self) -> bool {
        true
    }

    async fn transcribe(&self, samples: Arc<[f32]>, cancel: &CancellationToken) -> Result<String, VoiceError> {
        Ok(self.transcriber.transcribe(samples, cancel).await?)
    }
}

/// Stands for a server whose address the user has not entered yet.
pub struct NoServer;

impl NoServer {
    fn missing() -> VoiceError {
        needs("Enter the address of your speech server")
    }
}

#[async_trait]
impl Recognizer for NoServer {
    fn problem(&self) -> Option<VoiceError> {
        Some(Self::missing())
    }

    async fn prepare(&self) {}

    fn takes_unfinished(&self) -> bool {
        false
    }

    async fn transcribe(&self, _: Arc<[f32]>, _: &CancellationToken) -> Result<String, VoiceError> {
        Err(Self::missing())
    }
}
