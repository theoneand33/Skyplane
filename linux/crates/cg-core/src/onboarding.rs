//! Decides what the first-run assistant offers: the coding agents already signed in on this
//! computer, or manual setup.

use crate::capabilities::ProviderHealth;

/// A provider the assistant may offer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogEntry {
    pub id: String,
    pub title: String,
    /// Used when the provider lists no models itself.
    pub models: Vec<String>,
}

/// A signed-in agent. It carries no text from the provider's status, which can hold an email
/// address or a token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedAgent {
    pub id: String,
    pub title: String,
    pub default_model: String,
    pub models: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentStep {
    Checking,
    Detected(Vec<DetectedAgent>),
    Manual,
}

/// `healths` is `None` until the checks have finished.
pub fn agent_step(healths: Option<&[ProviderHealth]>, catalog: &[CatalogEntry], prefer_manual: bool) -> AgentStep {
    if prefer_manual {
        return AgentStep::Manual;
    }
    let Some(healths) = healths else { return AgentStep::Checking };
    let detected: Vec<_> = catalog
        .iter()
        .filter_map(|entry| {
            let health = healths.iter().find(|h| h.provider_id == entry.id && h.is_ready())?;
            let offered = &health.capabilities.available_models;
            let models = if offered.is_empty() { entry.models.clone() } else { offered.clone() };
            let preferred = &health.capabilities.default_model;
            let default_model = if models.contains(preferred) { preferred.clone() } else { models.first()?.clone() };
            Some(DetectedAgent { id: entry.id.clone(), title: entry.title.clone(), default_model, models })
        })
        .collect();
    if detected.is_empty() { AgentStep::Manual } else { AgentStep::Detected(detected) }
}
