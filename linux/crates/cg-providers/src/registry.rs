//! Creates providers by id and picks one to use.

use crate::api::{ApiProvider, Service, Transport};
use crate::cli::acp::{Acp, Profile};
use crate::cli::claude::{self, Claude};
use crate::cli::codex::{self, Codex};
use crate::cli::{CliProvider, Program};
use crate::keys::KeyStore;
use cg_core::capabilities::{AuthMode, ProviderHealth};
use cg_core::ports::ModelProvider;
use futures_util::future::join_all;
use std::sync::Arc;

/// Settings from outside the app, by the name of the environment variable.
pub type Environment = Box<dyn Fn(&str) -> Option<String> + Send + Sync>;

pub struct Registry {
    pub keys: Arc<dyn KeyStore>,
    pub transport: Arc<dyn Transport>,
    pub environment: Environment,
    /// Name and command line of an ACP agent the user added.
    pub custom_agent: Option<(String, String)>,
}

impl Registry {
    /// Every provider there is, in the order in which they are preferred.
    pub fn ids(&self) -> Vec<&'static str> {
        let local = self.local_server();
        let mut ids = vec![codex::ID, claude::ID, "acp-opencode", "acp-antigravity", "acp-cursor", "acp-devin"];
        ids.extend(self.custom_agent.is_some().then_some("acp-custom"));
        ids.extend(local.as_ref().map(Service::id));
        ids.extend(Service::HOSTED.iter().map(Service::id));
        ids
    }

    /// `None` for an unknown id.
    pub async fn provider(&self, id: &str, model: Option<&str>) -> Option<Arc<dyn ModelProvider>> {
        let model = model.map(str::trim).filter(|model| !model.is_empty());
        let agent = |profile| Some(Arc::new(CliProvider::new(Acp::new(profile, model))) as Arc<dyn ModelProvider>);
        match id {
            codex::ID => Some(Arc::new(CliProvider::new(Codex::new(Program("codex".into()), model)))),
            claude::ID => Some(Arc::new(CliProvider::new(Claude::new(Program("claude".into()), model)))),
            "acp-opencode" => agent(Profile::open_code()),
            "acp-antigravity" => agent(Profile::antigravity()),
            "acp-cursor" => agent(Profile::cursor()),
            "acp-devin" => agent(Profile::devin()),
            "acp-custom" => {
                let (name, command) = self.custom_agent.as_ref()?;
                agent(Profile::custom(name, command)?)
            }
            _ => {
                let service = Service::HOSTED.into_iter().chain(self.local_server()).find(|service| service.id() == id)?;
                let key = self.key(&service).await;
                Some(Arc::new(ApiProvider::new(service, model, key, self.transport.clone())))
            }
        }
    }

    /// The preferred provider if it is ready, or else the first one that is and costs nothing extra.
    /// A service that bills each request is only ever used when it is the preferred one.
    pub async fn choose(&self, preferred: Option<&str>, model: Option<&str>) -> Choice {
        let ids = self.ids();
        let model_for = |id: &str| if preferred == Some(id) { model } else { None };
        let providers = join_all(ids.iter().map(|id| self.provider(id, model_for(id)))).await;
        choose(preferred, providers.into_iter().flatten().collect()).await
    }

    fn local_server(&self) -> Option<Service> {
        (self.environment)("CLOUDGLIDE_OPENAI_BASE_URL").filter(|url| !url.trim().is_empty()).map(Service::Local)
    }

    async fn key(&self, service: &Service) -> Result<String, String> {
        // Each variable belongs to one service, so no key ever reaches another one.
        let (variable, prefer_variable) = match service {
            Service::Gemini => (Some("GEMINI_API_KEY"), false),
            Service::OpenAi | Service::Local(_) => (Some("OPENAI_API_KEY"), true),
            _ => (None, false),
        };
        let from_environment = variable.and_then(&self.environment).filter(|key| !key.trim().is_empty());
        if matches!(service, Service::Local(_)) {
            return Ok(from_environment.unwrap_or_default());
        }
        if prefer_variable && let Some(key) = from_environment {
            return Ok(key);
        }
        let stored = self.keys.load(service.id()).await;
        match (stored, from_environment) {
            (Ok(Some(key)), _) | (_, Some(key)) => Ok(key),
            (Ok(None), None) => Err(format!("Add a {} API key first.", service.name())),
            (Err(error), None) => Err(error.to_string()),
        }
    }
}

pub struct Choice {
    /// `None` when there are only services that bill each request, and none of them is preferred.
    pub provider: Option<Arc<dyn ModelProvider>>,
    pub healths: Vec<ProviderHealth>,
}

pub async fn choose(preferred: Option<&str>, providers: Vec<Arc<dyn ModelProvider>>) -> Choice {
    let healths = join_all(providers.iter().map(|provider| provider.health_check())).await;
    let is_free = |health: &ProviderHealth| health.capabilities.auth_mode != AuthMode::ApiKey;
    let position = |wanted: &dyn Fn(&ProviderHealth) -> bool| healths.iter().position(wanted);
    let chosen = position(&|health| health.available && Some(health.provider_id.as_str()) == preferred)
        .or_else(|| position(&|health| health.available && is_free(health)))
        .or_else(|| position(&is_free));
    Choice { provider: chosen.map(|at| providers[at].clone()), healths }
}
