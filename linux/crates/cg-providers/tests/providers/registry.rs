use crate::api::{Reply, answer, header, reply};
use crate::support::{context, decision_json};
use async_trait::async_trait;
use cg_core::capabilities::{AuthMode, ProviderCapabilities, ProviderHealth};
use cg_core::keys::{KeyError, KeyStore};
use cg_core::models::{ModelDecision, TurnContext};
use cg_core::ports::{ChunkHandler, ModelProvider, ProviderError};
use cg_providers::api::Service;
use cg_providers::registry::{KeySource, Registry, choose};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;

#[derive(Default)]
struct Keys(Mutex<HashMap<String, String>>);

#[async_trait]
impl KeyStore for Keys {
    async fn load(&self, id: &str) -> Result<Option<String>, KeyError> {
        Ok(self.0.lock().unwrap().get(id).cloned())
    }
    async fn save(&self, id: &str, key: &str) -> Result<(), KeyError> {
        self.0.lock().unwrap().insert(id.into(), key.into());
        Ok(())
    }
    async fn delete(&self, id: &str) -> Result<(), KeyError> {
        self.0.lock().unwrap().remove(id);
        Ok(())
    }
}

pub fn registry(stored: &[(&str, &str)], environment: &'static [(&str, &str)], transport: Arc<Reply>) -> Registry {
    let stored = stored.iter().map(|(id, key)| ((*id).to_owned(), (*key).to_owned())).collect();
    let environment: cg_providers::registry::Environment =
        Box::new(|name| environment.iter().find(|(known, _)| *known == name).map(|(_, value)| (*value).to_owned()));
    Registry::new(Arc::new(Keys(Mutex::new(stored))), transport, environment)
}

/// The key a service receives, `None` when it is not asked at all.
async fn key_sent(service: Service, stored: &[(&str, &str)], environment: &'static [(&str, &str)]) -> Option<String> {
    let transport = reply(200, answer(&service, &decision_json()));
    let registry = registry(stored, environment, transport.clone());
    let provider = registry.provider(service.id(), None).await.unwrap();
    let _ = provider.decide(&context(), &|_| {}, &CancellationToken::new()).await;
    let requests = transport.requests.lock().unwrap();
    let request = requests.first()?;
    let key = ["Authorization", "x-api-key", "x-goog-api-key"].iter().find_map(|name| header(request, name));
    Some(key.unwrap_or_default().trim_start_matches("Bearer ").to_owned())
}

#[tokio::test]
async fn a_key_only_reaches_the_service_it_was_stored_for() {
    let stored = [("openrouter-api", "for-openrouter"), ("anthropic-api", "for-anthropic")];
    assert_eq!(key_sent(Service::OpenRouter, &stored, &[]).await.as_deref(), Some("for-openrouter"));
    assert_eq!(key_sent(Service::Anthropic, &stored, &[]).await.as_deref(), Some("for-anthropic"));
    for service in [Service::Gemini, Service::OpenAi, Service::OpenCodeGo] {
        assert_eq!(key_sent(service.clone(), &stored, &[]).await, None, "{service:?}");
    }
}

#[tokio::test]
async fn only_known_variables_are_used() {
    const ALL: &[(&str, &str)] = &[
        ("OPENAI_API_KEY", "openai-variable"),
        ("GEMINI_API_KEY", "gemini-variable"),
        ("ANTHROPIC_API_KEY", "x"),
        ("OPENROUTER_API_KEY", "x"),
    ];
    assert_eq!(key_sent(Service::Gemini, &[], ALL).await.as_deref(), Some("gemini-variable"));
    assert_eq!(key_sent(Service::Gemini, &[("gemini-api", "stored")], ALL).await.as_deref(), Some("stored"));
    assert_eq!(key_sent(Service::OpenAi, &[("openai-api", "stored")], ALL).await.as_deref(), Some("openai-variable"));
    assert_eq!(key_sent(Service::Anthropic, &[], ALL).await, None);
    assert_eq!(key_sent(Service::OpenRouter, &[], ALL).await, None);
}

#[tokio::test]
async fn it_is_known_where_a_key_comes_from() {
    const BOTH: &[(&str, &str)] = &[("OPENAI_API_KEY", "x"), ("GEMINI_API_KEY", "x")];
    let registry = registry(&[("openai-api", "x"), ("gemini-api", "x")], BOTH, reply(200, ""));
    assert_eq!(registry.key_source("openai-api").await, Some(KeySource::Environment));
    assert_eq!(registry.key_source("gemini-api").await, Some(KeySource::Keyring));
    assert_eq!(registry.key_source("anthropic-api").await, None);
    assert_eq!(registry.key_source("codex-subscription").await, None);
}

#[tokio::test]
async fn every_listed_provider_can_be_made() {
    const LOCAL: &[(&str, &str)] = &[("SKYPLANE_DESKTOP_OPENAI_BASE_URL", "http://localhost:1234/v1")];
    let registry = registry(&[], LOCAL, reply(200, "")).with_custom_agent("My agent", "my-agent --acp");
    let ids = registry.ids();
    assert_eq!(ids.len(), 14);
    for id in ids {
        let capabilities = registry.provider(id, Some("  ")).await.unwrap().capabilities();
        assert_eq!(capabilities.provider_id, id);
        assert_eq!(registry.capabilities(id).unwrap(), capabilities);
        assert_eq!(capabilities.available_models.first(), Some(&capabilities.default_model), "{id}");
        if !matches!(id, "opencode-go" | "gemini-api") {
            let chosen = registry.provider(id, Some("other-model")).await.unwrap().capabilities();
            assert_eq!(chosen.default_model, "other-model", "{id}");
        }
    }
    assert!(registry.provider("nonsense", None).await.is_none());
}

struct Stub {
    id: &'static str,
    mode: AuthMode,
    available: bool,
}

#[async_trait]
impl ModelProvider for Stub {
    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            default_model: "m".into(),
            available_models: vec!["m".into()],
            ..ProviderCapabilities::new(self.id, self.id, self.mode)
        }
    }
    async fn health_check(&self) -> ProviderHealth {
        let state = if self.available { Ok(String::new()) } else { Err(ProviderError::UserFacing(String::new())) };
        ProviderHealth::new(self.capabilities(), state)
    }
    async fn decide(&self, _: &TurnContext, _: ChunkHandler<'_>, _: &CancellationToken) -> Result<ModelDecision, ProviderError> {
        unreachable!()
    }
}

#[tokio::test]
async fn a_paid_or_unofficial_service_is_never_chosen_silently() {
    use AuthMode::{ApiKey, LocalModel, SubscriptionCli, Unofficial};
    let chosen = async |preferred: Option<&str>, stubs: &[(&'static str, AuthMode, bool)]| {
        let stubs = stubs.iter().map(|(id, mode, available)| Stub { id, mode: *mode, available: *available });
        let choice = choose(preferred, stubs.map(|stub| Arc::new(stub) as Arc<dyn ModelProvider>).collect()).await;
        choice.provider.map(|provider| provider.capabilities().provider_id)
    };
    let (paid, signed_out) = (("paid", ApiKey, true), ("signed-out", SubscriptionCli, false));
    let (signed_in, local) = (("signed-in", SubscriptionCli, true), ("local", LocalModel, true));
    assert_eq!(chosen(None, &[]).await, None);
    assert_eq!(chosen(None, &[paid]).await, None);
    let unofficial = ("unofficial", Unofficial, true);
    assert_eq!(chosen(None, &[unofficial]).await, None);
    assert_eq!(chosen(None, &[unofficial, signed_in]).await.as_deref(), Some("signed-in"));
    assert_eq!(chosen(Some("unofficial"), &[signed_in, unofficial]).await.as_deref(), Some("unofficial"));
    assert_eq!(chosen(None, &[paid, signed_out]).await.as_deref(), Some("signed-out"));
    assert_eq!(chosen(None, &[signed_out, paid, signed_in]).await.as_deref(), Some("signed-in"));
    assert_eq!(chosen(None, &[signed_out, paid, local]).await.as_deref(), Some("local"));
    assert_eq!(chosen(Some("paid"), &[signed_in, paid]).await.as_deref(), Some("paid"));
    assert_eq!(chosen(Some("signed-out"), &[signed_out, signed_in]).await.as_deref(), Some("signed-in"));
}

#[tokio::test]
async fn an_agent_that_does_not_work_does_not_take_the_place_of_one_that_was_added() {
    let registry = registry(&[], &[], reply(200, "")).with_custom_agent("My agent", "my-agent --acp");
    for unusable in ["", "  ", "a-command-that-is-not-there"] {
        assert!(registry.add_custom_agent(unusable).await.is_err(), "{unusable:?}");
        assert_eq!(registry.capabilities("acp-custom").map(|kept| kept.display_name).as_deref(), Some("My agent"));
    }
}

#[tokio::test]
async fn a_key_is_kept_only_once_the_service_has_accepted_it() {
    let refusing = registry(&[], &[], reply(401, ""));
    assert!(refusing.save_key("openai-api", "sk-proj-1").await.is_err());
    assert_eq!(refusing.key_source("openai-api").await, None);
    assert!(refusing.save_key("codex-subscription", "x").await.is_err());
}
