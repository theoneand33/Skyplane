//! Model providers that are reached over HTTP with an API key.

mod service;
mod transport;

pub use service::{Failure, Service};
pub use transport::{Http, Request, Response, Transport, Unreachable};

use crate::cli::Question;
use crate::{decision, prompt};
use async_trait::async_trait;
use cg_core::capabilities::{AuthMode, ProviderCapabilities, ProviderHealth};
use cg_core::models::{ModelDecision, TurnContext};
use cg_core::ports::{ChunkHandler, ModelProvider, ProviderError};
use cg_core::trace::{self, Stage};
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

const TURN_LIMIT: Duration = Duration::from_secs(40);
const KEY_CHECK_LIMIT: Duration = Duration::from_secs(12);

pub struct ApiProvider {
    service: Service,
    model: String,
    /// The key, or what the user has to do to provide one.
    key: Result<String, String>,
    transport: Arc<dyn Transport>,
    limit: Duration,
    id: String,
}

impl ApiProvider {
    pub fn new(service: Service, model: Option<&str>, key: Result<String, String>, transport: Arc<dyn Transport>) -> Self {
        let model = service.model(model);
        Self { service, model, key, transport, limit: TURN_LIMIT, id: uuid::Uuid::new_v4().to_string() }
    }

    pub fn with_limit(self, limit: Duration) -> Self {
        Self { limit, ..self }
    }

    fn ready(&self) -> Result<&str, ProviderError> {
        let key = self.key.as_ref().map_err(|problem| ProviderError::UserFacing(problem.clone()))?;
        let is_local = matches!(self.service, Service::Local(_));
        let key = if is_local { key.trim() } else { self.service.check_key(key).map_err(|failure| self.error(failure))? };
        if self.service.accepts_model(&self.model) { Ok(key) } else { Err(self.error(Failure::InvalidModel)) }
    }

    fn error(&self, failure: Failure) -> ProviderError {
        user_facing(&self.service, failure)
    }
}

#[async_trait]
impl ModelProvider for ApiProvider {
    fn capabilities(&self) -> ProviderCapabilities {
        let is_local = matches!(self.service, Service::Local(_));
        let mut models: Vec<String> =
            if is_local { Vec::new() } else { self.service.models().iter().map(|model| (*model).to_owned()).collect() };
        if !models.contains(&self.model) && self.service.accepts_model(&self.model) {
            models.insert(0, self.model.clone());
        }
        ProviderCapabilities {
            provider_id: self.service.id().into(),
            display_name: self.service.name().into(),
            auth_mode: if is_local { AuthMode::LocalModel } else { AuthMode::ApiKey },
            supports_images: self.service.accepts_model(&self.model),
            supports_cancellation: true,
            default_model: self.model.clone(),
            available_models: models,
            notes: if is_local { "Runs on a server you chose." } else { "Billed by the service for each request." }.into(),
        }
    }

    /// Looks only at the settings: asking the service would cost time at every start.
    async fn health_check(&self) -> ProviderHealth {
        let (available, reason) = match self.ready() {
            Ok(_) => (true, "Ready".into()),
            Err(error) => (false, error.to_string()),
        };
        let capabilities = self.capabilities();
        ProviderHealth { provider_id: capabilities.provider_id.clone(), available, reason, capabilities }
    }

    async fn decide(
        &self,
        context: &TurnContext,
        _on_chunk: ChunkHandler<'_>,
        cancel: &CancellationToken,
    ) -> Result<ModelDecision, ProviderError> {
        let key = self.ready()?;
        let question = Question { text: prompt::for_step(context), jpeg: context.frame.jpeg.clone() };
        let conversation = format!("{}-{}", self.id, context.task_id);
        let request = self.service.question(key, &self.model, &question, &conversation);
        trace::mark(Stage::RequestSent);
        let send = send(&self.service, self.transport.as_ref(), request, self.limit);
        let reply =
            cancel.run_until_cancelled(send).await.ok_or(ProviderError::Cancelled)?.map_err(|failure| self.error(failure))?;
        trace::mark(Stage::AnswerComplete);
        let answer = self.service.answer(&reply).ok_or_else(|| self.error(Failure::Unreadable))?;
        decision::parse(answer).map_err(|_| self.error(Failure::Unreadable))
    }
}

/// Asks the service whether the key works. This sends no prompt and costs nothing.
pub async fn verify_key(service: &Service, key: &str, transport: &dyn Transport) -> Result<(), ProviderError> {
    let check = async {
        let request = service.key_check(service.check_key(key)?);
        let reply = send(service, transport, request, KEY_CHECK_LIMIT).await;
        // An unreadable reply comes from something between here and the service.
        let reply = reply.map_err(|failure| if failure == Failure::Unreadable { Failure::Unreachable } else { failure })?;
        if service.confirms_key(&reply) { Ok(()) } else { Err(Failure::Unreachable) }
    };
    check.await.map_err(|failure| user_facing(service, failure))
}

async fn send(service: &Service, transport: &dyn Transport, request: Request, limit: Duration) -> Result<Value, Failure> {
    let is_safe = request.url.starts_with("https://") || matches!(service, Service::Local(_));
    if !is_safe {
        return Err(Failure::Unreachable);
    }
    let response =
        timeout(limit, transport.send(request)).await.map_err(|_| Failure::TimedOut)?.map_err(|_| Failure::Unreachable)?;
    match service.failure(&response) {
        Some(failure) => Err(failure),
        None => serde_json::from_slice(&response.body).map_err(|_| Failure::Unreadable),
    }
}

fn user_facing(service: &Service, failure: Failure) -> ProviderError {
    ProviderError::UserFacing(failure.message(service))
}
