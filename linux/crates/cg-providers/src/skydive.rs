//! OpenAI's Skydive: a model that watches the screen as a video and answers with the hands' commands.
//!
//! Nobody promises that its interface stays as it is, or that it admits other applications. What is known of it
//! comes from <https://github.com/colonelpanic8/freefall/blob/main/docs/protocol.md> (MIT). Skyplane names itself
//! there and never passes for OpenAI's own application.
//!
//! Skydive works in one long session, while the engine asks for one step at a time. So a session lasts for one turn:
//! [`commands`] makes steps of what Skydive sends, and the next question brings it the results and the new picture.

mod account;
mod commands;
mod events;
mod offer;
mod peer;
mod session;
mod video;
mod view;

use crate::api::Transport;
use async_trait::async_trait;
use cg_core::capabilities::{AuthMode, ProviderCapabilities, ProviderHealth};
use cg_core::models::{ModelDecision, TurnContext};
use cg_core::ports::{ChunkHandler, ModelProvider, ProviderError};
use cg_core::trace::{self, Stage};
use offer::Desk;
use session::Session;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

pub use account::sign_in_file;

pub const ID: &str = "skydive";
const MODELS: [&str; 2] = ["sd-fast", "sd-ultrafast"];
/// The engine does not say when it gives up a turn. A session costs the user's allowance for as long as it lasts.
const IDLE_LIMIT: Duration = Duration::from_secs(30);

pub struct Skydive {
    desk: Desk,
    session: Arc<Mutex<Option<Session>>>,
    /// How many questions there were.
    asked: Arc<AtomicU64>,
}

impl Skydive {
    /// `sign_in` is the file in which Codex keeps the user's sign-in.
    pub fn new(model: Option<&str>, sign_in: PathBuf, transport: Arc<dyn Transport>) -> Self {
        let model = model.unwrap_or(MODELS[0]).to_owned();
        Self { desk: Desk::new(model, sign_in, transport), session: Arc::default(), asked: Arc::default() }
    }

    async fn step(
        &self,
        kept: &mut Option<Session>,
        context: &TurnContext,
        on_chunk: ChunkHandler<'_>,
    ) -> Result<ModelDecision, ProviderError> {
        if !kept.as_ref().is_some_and(|session| session.is_for(context)) {
            // The old one ends before the new one begins.
            *kept = None;
            *kept = Some(Session::open(&self.desk, context).await?);
        }
        let session = kept.as_mut().ok_or(ProviderError::Cancelled)?;
        session.step(context, on_chunk).await
    }

    fn end_when_idle(&self) {
        let (session, asked) = (self.session.clone(), self.asked.clone());
        let last = asked.load(Ordering::Relaxed);
        tokio::spawn(async move {
            tokio::time::sleep(IDLE_LIMIT).await;
            let mut kept = session.lock().await;
            if asked.load(Ordering::Relaxed) == last {
                *kept = None;
            }
        });
    }
}

#[async_trait]
impl ModelProvider for Skydive {
    fn capabilities(&self) -> ProviderCapabilities {
        let mut models: Vec<String> = MODELS.map(Into::into).into();
        if !models.contains(&self.desk.model) {
            models.insert(0, self.desk.model.clone());
        }
        // The one in use comes first, as with the other providers.
        models.sort_by_key(|model| *model != self.desk.model);
        ProviderCapabilities {
            provider_id: ID.into(),
            display_name: "Skydive".into(),
            auth_mode: AuthMode::Unofficial,
            supports_images: true,
            supports_cancellation: true,
            default_model: self.desk.model.clone(),
            available_models: models,
            takes_small_steps: true,
            notes: "Unofficial. Uses the Skydive allowance of the ChatGPT account that Codex is signed in to.".into(),
        }
    }

    /// Looks only at the sign-in: whether the account may use Skydive shows only in a session, which costs allowance.
    async fn health_check(&self) -> ProviderHealth {
        ProviderHealth::new(self.capabilities(), self.desk.account().map(|_| "Signed in through Codex".into()))
    }

    async fn decide(
        &self,
        context: &TurnContext,
        on_chunk: ChunkHandler<'_>,
        cancel: &CancellationToken,
    ) -> Result<ModelDecision, ProviderError> {
        if context.is_look() {
            return Err(told("Skydive cannot watch in the background. Choose another agent for that."));
        }
        let mut kept = cancel.run_until_cancelled(self.session.lock()).await.ok_or(ProviderError::Cancelled)?;
        self.asked.fetch_add(1, Ordering::Relaxed);
        let step = cancel.run_until_cancelled(self.step(&mut kept, context, on_chunk)).await;
        let result = step.unwrap_or(Err(ProviderError::Cancelled));
        match &result {
            Ok(decision) if !decision.done => self.end_when_idle(),
            _ => *kept = None,
        }
        trace::mark(Stage::AnswerComplete);
        result
    }

    async fn shutdown(&self) {
        *self.session.lock().await = None;
    }
}

fn told(message: impl Into<String>) -> ProviderError {
    ProviderError::UserFacing(message.into())
}
