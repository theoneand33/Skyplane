//! Creates providers by id and picks one to use.

use crate::api::{ApiProvider, Service, Transport, verify_key};
use crate::cli::acp::{Acp, Profile};
use crate::cli::claude::{self, Claude};
use crate::cli::codex::{self, Codex};
use crate::cli::{CliProvider, SUBSCRIPTIONS, Subscription};
use crate::prompt::Controls;
use crate::skydive::{self, Skydive};
use cg_core::capabilities::{AuthMode, ProviderCapabilities, ProviderHealth};
use cg_core::keys::{KeyError, KeyStore};
use cg_core::ports::{ModelProvider, ProviderError};
use futures_util::future::join_all;
use std::sync::{Arc, Mutex, PoisonError};

pub use crate::cli::acp::CUSTOM;

/// Settings from outside the app, by the name of the environment variable.
pub type Environment = Box<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// The command-line tools are told only what changed in the list of controls since the message before, and name a
/// control by an id. Set to 0, this has them told the whole list each time, and name places.
const TREE_CHANGES: &str = "SKYPLANE_DESKTOP_TREE_CHANGES";

pub struct Registry {
    keys: Arc<dyn KeyStore>,
    transport: Arc<dyn Transport>,
    environment: Environment,
    /// The ACP agent the user added.
    custom_agent: Mutex<Option<Profile>>,
}

/// Where a service's key comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeySource {
    Keyring,
    Environment,
}

impl Registry {
    pub fn new(keys: Arc<dyn KeyStore>, transport: Arc<dyn Transport>, environment: Environment) -> Self {
        Self { keys, transport, environment, custom_agent: Mutex::default() }
    }

    /// With the agent that this command line starts, if it names one. Nobody looks whether that works.
    pub fn with_custom_agent(self, name: &str, command: &str) -> Self {
        Self { custom_agent: Mutex::new(Profile::custom(name, command)), ..self }
    }

    /// Takes the agent that this command line starts, once it is ready. Until then, and if it is not, the one before stays.
    pub async fn add_custom_agent(&self, command: &str) -> Result<(), ProviderError> {
        let profile = Profile::custom("", command)
            .ok_or_else(|| ProviderError::UserFacing("Enter the command that starts the agent.".into()))?;
        let health = CliProvider::new(Acp::new(profile.clone(), None)).health_check().await;
        if !health.is_ready() {
            return Err(ProviderError::UserFacing(health.reason));
        }
        *self.custom_agent.lock().unwrap_or_else(PoisonError::into_inner) = Some(profile);
        Ok(())
    }

    /// Keeps a key for a service, once that has accepted it.
    pub async fn save_key(&self, id: &str, key: &str) -> Result<(), ProviderError> {
        let service = Self::hosted(id)?;
        verify_key(&service, key, self.transport.as_ref()).await?;
        self.keys.save(service.id(), key.trim()).await.map_err(unkept)
    }

    pub async fn remove_key(&self, id: &str) -> Result<(), ProviderError> {
        self.keys.delete(Self::hosted(id)?.id()).await.map_err(unkept)
    }

    /// The service with this id, if it is one that takes a key.
    pub fn hosted(id: &str) -> Result<Service, ProviderError> {
        Service::HOSTED.into_iter().find(|service| service.id() == id).ok_or_else(|| {
            let ids: Vec<_> = Service::HOSTED.iter().map(Service::id).collect();
            let problem = format!("There is no provider called {id} that uses an API key. Known: {}.", ids.join(", "));
            ProviderError::UserFacing(problem)
        })
    }

    /// Where the keys are, for others that need some.
    pub fn keys(&self) -> Arc<dyn KeyStore> {
        self.keys.clone()
    }

    /// Every provider there is, in the order in which they are preferred.
    pub fn ids(&self) -> Vec<&'static str> {
        let local = self.local_server();
        let mut ids: Vec<_> = SUBSCRIPTIONS.iter().map(|subscription| subscription.id).collect();
        ids.push(skydive::ID);
        ids.extend(self.custom_agent().is_some().then_some(CUSTOM));
        ids.extend(local.as_ref().map(Service::id));
        ids.extend(Service::HOSTED.iter().map(Service::id));
        ids
    }

    /// `None` for an unknown id.
    pub async fn provider(&self, id: &str, model: Option<&str>) -> Option<Arc<dyn ModelProvider>> {
        let key = match self.service(id) {
            Some(service) => self.key(&service).await.map(|(key, _)| key),
            None => Err(String::new()),
        };
        self.make(id, model, key)
    }

    /// What a provider offers, without a look at its key or its sign-in.
    pub fn capabilities(&self, id: &str) -> Option<ProviderCapabilities> {
        Some(self.make(id, None, Err(String::new()))?.capabilities())
    }

    /// `None` if it has no key, or needs none.
    pub async fn key_source(&self, id: &str) -> Option<KeySource> {
        self.key(&self.service(id)?).await.ok().map(|(_, source)| source)
    }

    /// The tool whose sign-in the provider uses.
    pub fn sign_in(id: &str) -> Option<&'static Subscription> {
        Subscription::find(if id == skydive::ID { codex::ID } else { id })
    }

    /// `key` is only for a service.
    fn make(&self, id: &str, model: Option<&str>, key: Result<String, String>) -> Option<Arc<dyn ModelProvider>> {
        let model = model.map(str::trim).filter(|model| !model.is_empty());
        let is_off = (self.environment)(TREE_CHANGES).is_some_and(|value| value.trim() == "0");
        let tells = if is_off { Controls::Whole } else { Controls::Ids };
        let agent = |profile| Some(Arc::new(CliProvider::telling(Acp::new(profile, model), tells)) as Arc<dyn ModelProvider>);
        match id {
            codex::ID => Some(Arc::new(CliProvider::telling(Codex::new(Subscription::find(id)?.program(), model), tells))),
            claude::ID => Some(Arc::new(CliProvider::telling(Claude::new(Subscription::find(id)?.program(), model), tells))),
            skydive::ID => {
                let sign_in = skydive::sign_in_file((self.environment)("CODEX_HOME"));
                Some(Arc::new(Skydive::new(model, sign_in, self.transport.clone())))
            }
            CUSTOM => agent(self.custom_agent()?),
            _ => match Profile::of(id) {
                Some(profile) => agent(profile),
                None => Some(Arc::new(ApiProvider::new(self.service(id)?, model, key, self.transport.clone()))),
            },
        }
    }

    /// The preferred provider if it is ready, or else the first one that is and costs nothing extra.
    /// A service that bills each request, or that is unofficial, is only ever used when it is the preferred one.
    pub async fn choose(&self, preferred: Option<&str>, model: Option<&str>) -> Choice {
        let ids = self.ids();
        let model_for = |id: &str| if preferred == Some(id) { model } else { None };
        let providers = join_all(ids.iter().map(|id| self.provider(id, model_for(id)))).await;
        choose(preferred, providers.into_iter().flatten().collect()).await
    }

    fn custom_agent(&self) -> Option<Profile> {
        self.custom_agent.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn service(&self, id: &str) -> Option<Service> {
        Service::HOSTED.into_iter().chain(self.local_server()).find(|service| service.id() == id)
    }

    fn local_server(&self) -> Option<Service> {
        (self.environment)("SKYPLANE_DESKTOP_OPENAI_BASE_URL").filter(|url| !url.trim().is_empty()).map(Service::Local)
    }

    async fn key(&self, service: &Service) -> Result<(String, KeySource), String> {
        // Each variable belongs to one service, so no key ever reaches another one.
        let (variable, prefer_variable) = match service {
            Service::Gemini => (Some("GEMINI_API_KEY"), false),
            Service::OpenAi | Service::Local(_) => (Some("OPENAI_API_KEY"), true),
            _ => (None, false),
        };
        let from_environment = variable.and_then(&self.environment).filter(|key| !key.trim().is_empty());
        if matches!(service, Service::Local(_)) {
            return Ok((from_environment.unwrap_or_default(), KeySource::Environment));
        }
        if prefer_variable && let Some(key) = from_environment {
            return Ok((key, KeySource::Environment));
        }
        let stored = self.keys.load(service.id()).await;
        match (stored, from_environment) {
            (Ok(Some(key)), _) => Ok((key, KeySource::Keyring)),
            (_, Some(key)) => Ok((key, KeySource::Environment)),
            (Ok(None), None) => Err(format!("Add a {} API key first.", service.name())),
            (Err(error), None) => Err(error.to_string()),
        }
    }
}

fn unkept(error: KeyError) -> ProviderError {
    ProviderError::UserFacing(error.to_string())
}

pub struct Choice {
    /// `None` when there are only providers that the user has to pick, and none of them is preferred.
    pub provider: Option<Arc<dyn ModelProvider>>,
    pub healths: Vec<ProviderHealth>,
}

pub async fn choose(preferred: Option<&str>, providers: Vec<Arc<dyn ModelProvider>>) -> Choice {
    let healths = join_all(providers.iter().map(|provider| provider.health_check())).await;
    let needs_no_choice =
        |health: &ProviderHealth| matches!(health.capabilities.auth_mode, AuthMode::SubscriptionCli | AuthMode::LocalModel);
    let position = |wanted: &dyn Fn(&ProviderHealth) -> bool| healths.iter().position(wanted);
    let chosen = position(&|health| health.is_ready() && Some(health.provider_id.as_str()) == preferred)
        .or_else(|| position(&|health| health.is_ready() && needs_no_choice(health)))
        .or_else(|| position(&needs_no_choice));
    Choice { provider: chosen.map(|at| providers[at].clone()), healths }
}
