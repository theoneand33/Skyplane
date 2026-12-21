//! The interfaces through which the turn engine reaches the model, the screen and the desktop.
//!
//! Every call that can take long receives a [`CancellationToken`]. An implementation must return
//! promptly once it is cancelled, and must first undo any input state it created (a pressed button,
//! a held modifier).

use crate::capabilities::{ProviderCapabilities, ProviderHealth};
use crate::models::{ActionOutcome, DesktopAction, ModelDecision, ScreenAnnotation, ScreenFrame, TurnContext};
use async_trait::async_trait;
use tokio_util::sync::CancellationToken;

/// A part of a decision that is already complete while the rest still streams in.
#[derive(Debug, Clone)]
pub enum DecisionChunk {
    Action { action: DesktopAction, index: usize },
    Annotation(ScreenAnnotation),
    StatusLabel(String),
}

/// Receives chunks in order. It never blocks.
pub type ChunkHandler<'a> = &'a (dyn Fn(DecisionChunk) + Send + Sync);

#[derive(Debug, Clone, thiserror::Error)]
pub enum ProviderError {
    #[error("Cancelled")]
    Cancelled,
    /// A message written by Cloudglide, free of credentials, that is shown to the user as it is.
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

#[async_trait]
pub trait ScreenCapture: Send + Sync {
    /// The most recent frame of the running stream.
    async fn latest_frame(&self) -> Result<ScreenFrame, CaptureError>;
    /// A frame captured after this call.
    async fn fresh_frame(&self) -> Result<ScreenFrame, CaptureError>;
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum DesktopError {
    #[error("Cancelled")]
    Cancelled,
    #[error("{0}")]
    Failed(String),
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

    /// Moves the real pointer to where `action` will act and returns once it is there. Returns
    /// `false` when this executor moves no pointer for the action; the engine then waits a fixed
    /// time, so the on-screen preview can arrive, before it checks the frame again.
    async fn prepare_pointer(
        &self,
        _action: &DesktopAction,
        _frame: &ScreenFrame,
        _cancel: &CancellationToken,
    ) -> Result<bool, DesktopError> {
        Ok(false)
    }
}
