//! The model providers, as the setup needs them.

use async_trait::async_trait;
use cg_core::capabilities::{AuthMode, ProviderCapabilities, ProviderHealth, Readiness};
use cg_core::ports::{ModelProvider, ProviderError};
use cg_providers::api::{Service, verify_key};
use cg_providers::cli::Subscription;
use cg_providers::registry::{CUSTOM, KeySource, Registry};
use cg_ui::setup::{AgentKind, AgentStatus};
use std::sync::{Arc, PoisonError};
use tokio::task::JoinSet;

pub struct Checked {
    pub health: ProviderHealth,
    pub status: AgentStatus,
}

/// Errors are in words for the user.
#[async_trait]
pub trait Agents: Send + Sync {
    /// Every provider, in the order in which they are preferred.
    fn list(&self) -> Vec<ProviderCapabilities>;
    async fn check(self: Arc<Self>) -> Vec<Checked>;
    async fn provider(&self, id: &str, model: &str) -> Option<Arc<dyn ModelProvider>>;
    /// Returns once the user is signed in. Dropping it stops the sign-in.
    async fn sign_in(&self, id: &str) -> Result<(), String>;
    /// Adds the agent with this command line to the list.
    async fn add(&self, command: &str) -> Result<(), String>;
    /// Stores a key that works.
    async fn save_key(&self, id: &str, key: &str) -> Result<(), String>;
    async fn remove_key(&self, id: &str) -> Result<(), String>;
}

pub fn kind(capabilities: &ProviderCapabilities) -> AgentKind {
    match capabilities.auth_mode {
        AuthMode::ApiKey => AgentKind::Key,
        AuthMode::LocalModel => AgentKind::Local,
        AuthMode::Unofficial => AgentKind::Unofficial,
        AuthMode::SubscriptionCli if capabilities.provider_id == CUSTOM => AgentKind::Custom,
        AuthMode::SubscriptionCli => AgentKind::Subscription,
    }
}

/// What the user knows the provider by.
pub fn name(capabilities: &ProviderCapabilities) -> String {
    Subscription::find(&capabilities.provider_id).map_or(&*capabilities.display_name, |known| known.name).to_owned()
}

#[async_trait]
impl Agents for Registry {
    fn list(&self) -> Vec<ProviderCapabilities> {
        self.ids().into_iter().filter_map(|id| self.capabilities(id)).collect()
    }

    async fn check(self: Arc<Self>) -> Vec<Checked> {
        let mut checks = JoinSet::new();
        for (index, id) in self.ids().into_iter().enumerate() {
            let registry = self.clone();
            checks.spawn(async move {
                let health = registry.provider(id, None).await?.health_check().await;
                let status = match registry.key_source(id).await {
                    _ if Self::sign_in(id).is_some_and(|known| !known.is_installed()) => AgentStatus::NotInstalled,
                    _ if health.readiness == Readiness::Unclear => AgentStatus::Unclear,
                    _ if health.readiness == Readiness::NeedsUser => AgentStatus::SignedOut,
                    Some(KeySource::Environment) => AgentStatus::FromEnvironment,
                    Some(KeySource::Keyring) | None => AgentStatus::Ready,
                };
                Some((index, Checked { health, status }))
            });
        }
        let mut checked: Vec<_> = checks.join_all().await.into_iter().flatten().collect();
        checked.sort_by_key(|(index, _)| *index);
        checked.into_iter().map(|(_, checked)| checked).collect()
    }

    async fn provider(&self, id: &str, model: &str) -> Option<Arc<dyn ModelProvider>> {
        Self::provider(self, id, Some(model)).await
    }

    async fn sign_in(&self, id: &str) -> Result<(), String> {
        let subscription = Self::sign_in(id).ok_or("This agent has no sign-in.")?;
        subscription.sign_in().await.map_err(message)?;
        let provider = Self::provider(self, id, None).await.ok_or("This agent is not known.")?;
        if provider.health_check().await.is_ready() { Ok(()) } else { Err("Account not verified. Try reconnecting.".into()) }
    }

    async fn add(&self, command: &str) -> Result<(), String> {
        let custom = Some((String::new(), command.to_owned()));
        let before = std::mem::replace(&mut *self.custom_agent.lock().unwrap_or_else(PoisonError::into_inner), custom);
        let health = match Self::provider(self, CUSTOM, None).await {
            Some(provider) => provider.health_check().await,
            None => return Err("Enter the command that starts the agent.".into()),
        };
        if health.is_ready() {
            return Ok(());
        }
        *self.custom_agent.lock().unwrap_or_else(PoisonError::into_inner) = before;
        Err(health.reason)
    }

    async fn save_key(&self, id: &str, key: &str) -> Result<(), String> {
        let service = Service::HOSTED.into_iter().find(|service| service.id() == id).ok_or("This agent takes no API key.")?;
        verify_key(&service, key, self.transport.as_ref()).await.map_err(message)?;
        self.keys.save(id, key.trim()).await.map_err(|error| error.to_string())
    }

    async fn remove_key(&self, id: &str) -> Result<(), String> {
        self.keys.delete(id).await.map_err(|error| error.to_string())
    }
}

fn message(error: ProviderError) -> String {
    error.to_string()
}
