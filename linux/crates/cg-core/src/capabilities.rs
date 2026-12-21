//! What a model provider can do and whether it is ready.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthMode {
    /// A signed-in command-line tool; its credentials stay with that tool.
    SubscriptionCli,
    ApiKey,
    LocalModel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderCapabilities {
    pub provider_id: String,
    pub display_name: String,
    pub auth_mode: AuthMode,
    pub supports_images: bool,
    pub supports_cancellation: bool,
    pub default_model: String,
    pub available_models: Vec<String>,
    pub notes: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderHealth {
    pub provider_id: String,
    pub available: bool,
    pub reason: String,
    pub capabilities: ProviderCapabilities,
}
