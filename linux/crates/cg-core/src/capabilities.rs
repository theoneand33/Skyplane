//! What a model provider can do and whether it is ready.

use crate::ports::ProviderError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthMode {
    /// A signed-in command-line tool; its credentials stay with that tool.
    SubscriptionCli,
    ApiKey,
    LocalModel,
    /// A subscription that Skyplane uses by itself, over an interface nobody promises to keep. Only ever used when it is
    /// the preferred one, and never to look in the background.
    Unofficial,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderCapabilities {
    pub provider_id: String,
    pub display_name: String,
    pub auth_mode: AuthMode,
    pub supports_images: bool,
    pub default_model: String,
    pub available_models: Vec<String>,
    /// It works like a hand: one small movement at a time, each a new wish made with the last one's result in view. So the same
    /// action again is meant, except for a key that can press a button, and a task takes many more steps.
    pub takes_small_steps: bool,
}

impl ProviderCapabilities {
    /// A model that sees pictures and decides on whole steps.
    pub fn new(id: impl Into<String>, name: impl Into<String>, auth_mode: AuthMode) -> Self {
        Self {
            provider_id: id.into(),
            display_name: name.into(),
            auth_mode,
            supports_images: true,
            default_model: String::new(),
            available_models: Vec::new(),
            takes_small_steps: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Readiness {
    Ready,
    /// The user has to do something first, such as sign in.
    NeedsUser,
    /// The check itself failed, for example because it took too long.
    Unclear,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderHealth {
    pub provider_id: String,
    pub readiness: Readiness,
    pub reason: String,
    pub capabilities: ProviderCapabilities,
}

impl ProviderHealth {
    /// `state` says why the provider is ready, or what is in the way.
    pub fn new(capabilities: ProviderCapabilities, state: Result<String, ProviderError>) -> Self {
        let (readiness, reason) = match state {
            Ok(reason) => (Readiness::Ready, reason),
            Err(ProviderError::UserFacing(reason)) => (Readiness::NeedsUser, reason),
            Err(error) => (Readiness::Unclear, error.to_string()),
        };
        Self { provider_id: capabilities.provider_id.clone(), readiness, reason, capabilities }
    }

    pub fn is_ready(&self) -> bool {
        self.readiness == Readiness::Ready
    }
}
