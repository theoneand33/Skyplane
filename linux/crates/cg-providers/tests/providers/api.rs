use crate::support::{PICTURE_BASE64, context, decision_json, shown};
use async_trait::async_trait;
use cg_core::models::ModelDecision;
use cg_core::ports::{ModelProvider, ProviderError};
use cg_providers::api::{ApiProvider, Failure, Request, Response, Service, Transport, Unreachable, verify_key};
use cg_providers::prompt::INSTRUCTIONS;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// Gives the same reply to every request and remembers the requests.
pub struct Reply {
    status: u16,
    body: String,
    delay: Duration,
    pub requests: Mutex<Vec<Request>>,
}

#[async_trait]
impl Transport for Reply {
    async fn send(&self, request: Request) -> Result<Response, Unreachable> {
        self.requests.lock().unwrap().push(request);
        tokio::time::sleep(self.delay).await;
        Ok(Response { status: self.status, body: self.body.clone().into(), retry_after: None })
    }
}

pub fn reply(status: u16, body: impl ToString) -> Arc<Reply> {
    Arc::new(Reply { status, body: body.to_string(), delay: Duration::ZERO, requests: Mutex::default() })
}

impl Reply {
    fn slow() -> Arc<Self> {
        Arc::new(Self { status: 200, body: String::new(), delay: Duration::from_secs(30), requests: Mutex::default() })
    }

    pub fn only_request(&self) -> Request {
        let requests = self.requests.lock().unwrap();
        assert_eq!(requests.len(), 1);
        requests[0].clone()
    }
}

struct Offline;

#[async_trait]
impl Transport for Offline {
    async fn send(&self, _: Request) -> Result<Response, Unreachable> {
        Err(Unreachable)
    }
}

pub fn header<'r>(request: &'r Request, name: &str) -> Option<&'r str> {
    request.headers.iter().find(|(header, _)| *header == name).map(|(_, value)| value.as_str())
}

/// A service's reply that contains this text as the answer.
pub fn answer(service: &Service, text: &str) -> Value {
    match service {
        Service::Anthropic => json!({
            "content": [{"type": "thinking", "thinking": "hidden"}, {"type": "text", "text": text}],
            "usage": {"input_tokens": 100, "cache_read_input_tokens": 90, "output_tokens": 10},
        }),
        Service::Gemini => json!({
            "candidates": [{"content": {"parts": [{"text": "hidden", "thought": true}, {"text": text}]}}],
            "usageMetadata": {"promptTokenCount": 100, "cachedContentTokenCount": 90, "candidatesTokenCount": 10},
        }),
        _ => json!({
            "choices": [{"message": {"content": text}}],
            "usage": {"prompt_tokens": 100, "completion_tokens": 10, "prompt_tokens_details": {"cached_tokens": 90}, "cost": 0.0025},
        }),
    }
}

fn services() -> Vec<Service> {
    Service::HOSTED.into_iter().chain([Service::Local("http://localhost:11434/v1/".into())]).collect()
}

async fn ask(service: &Service, transport: &Arc<Reply>) -> Result<ModelDecision, ProviderError> {
    provider(service.clone(), transport.clone()).decide(&context(), &|_| {}, &CancellationToken::new()).await
}

fn provider(service: Service, transport: Arc<dyn Transport>) -> ApiProvider {
    ApiProvider::new(service, None, Ok("test-key".into()), transport)
}

#[tokio::test]
async fn every_service_gets_the_question_and_the_screenshot() {
    for service in services() {
        let transport = reply(200, answer(&service, &decision_json()));
        let decision = ask(&service, &transport).await.unwrap();
        assert_eq!((decision.actions[0].x, decision.spoken_reply.as_str(), decision.done), (Some(120.0), "Saving", false));
        let usage = decision.usage.unwrap();
        assert_eq!([usage.input_tokens, usage.cached_input_tokens, usage.output_tokens], [100, 90, 10], "{service:?}");

        let request = transport.only_request();
        let body = request.body.unwrap().to_string();
        let instructions = serde_json::to_string(&*INSTRUCTIONS).unwrap();
        for part in [instructions.as_str(), PICTURE_BASE64, "Click the Save button"] {
            assert!(body.contains(part), "{service:?} was not sent {}", &part[..part.len().min(30)]);
        }
    }
}

#[tokio::test]
async fn requests_have_the_shape_each_service_expects() {
    let sent = async |service: Service| {
        let transport = reply(200, answer(&service, &decision_json()));
        ask(&service, &transport).await.unwrap();
        transport.only_request()
    };
    let picture = format!("data:image/jpeg;base64,{PICTURE_BASE64}");

    let request = sent(Service::OpenRouter).await;
    let body = request.body.as_ref().unwrap();
    assert_eq!(request.url, "https://openrouter.ai/api/v1/chat/completions");
    assert_eq!((header(&request, "Authorization"), header(&request, "X-Title")), (Some("Bearer test-key"), Some("Skyplane")));
    assert_eq!(
        (&body["model"], &body["stream"], body.get("temperature")),
        (&json!("anthropic/claude-sonnet-5.5"), &json!(false), None)
    );
    assert_eq!(body["messages"][1]["content"][1]["image_url"]["url"], picture);

    let request = sent(Service::Anthropic).await;
    let body = request.body.as_ref().unwrap();
    assert_eq!(request.url, "https://api.anthropic.com/v1/messages");
    assert_eq!((header(&request, "x-api-key"), header(&request, "anthropic-version")), (Some("test-key"), Some("2023-06-01")));
    assert_eq!((&body["model"], body.get("temperature")), (&json!("claude-sonnet-5-5"), None));
    assert_eq!(body["messages"][0]["content"][0]["source"]["data"], PICTURE_BASE64, "the picture comes before the question");

    let request = sent(Service::Gemini).await;
    let body = request.body.as_ref().unwrap();
    assert_eq!(request.url, "https://generativelanguage.googleapis.com/v1beta/models/gemini-4-neon:generateContent");
    assert_eq!(header(&request, "x-goog-api-key"), Some("test-key"));
    assert_eq!(body["contents"][0]["parts"][1]["inlineData"]["data"], PICTURE_BASE64);
    assert_eq!(body["generationConfig"]["responseMimeType"], "application/json");

    let request = sent(Service::OpenAi).await;
    let body = request.body.as_ref().unwrap();
    assert_eq!(request.url, "https://api.openai.com/v1/chat/completions");
    assert_eq!(body["messages"][1]["content"][1]["image_url"], json!({"url": picture, "detail": "high"}));

    let request = sent(Service::Local("http://localhost:11434/v1/".into())).await;
    assert_eq!(request.url, "http://localhost:11434/v1/chat/completions");
}

#[tokio::test]
async fn opencode_go_sees_one_conversation_per_task() {
    let transport = reply(200, answer(&Service::OpenCodeGo, &decision_json()));
    let provider = provider(Service::OpenCodeGo, transport.clone());
    for task_id in [1, 1, 2] {
        let mut context = context();
        context.task_id = task_id;
        provider.decide(&context, &|_| {}, &CancellationToken::new()).await.unwrap();
    }
    let requests = transport.requests.lock().unwrap();
    let conversations: Vec<_> = requests.iter().map(|request| header(request, "x-opencode-session").unwrap()).collect();
    assert!(conversations[0] == conversations[1] && conversations[1] != conversations[2], "{conversations:?}");
}

#[tokio::test]
async fn thoughts_never_become_actions() {
    let thought = json!({"candidates": [{"content": {"parts": [{"thought": true, "text": decision_json()}]}}]});
    let message = shown(ask(&Service::Gemini, &reply(200, thought)).await);
    assert_eq!(message, Failure::Unreadable.message(&Service::Gemini));
}

#[tokio::test]
async fn errors_are_explained_without_the_services_words() {
    let status = [
        (301, Failure::Unreachable),
        (307, Failure::Unreachable),
        (400, Failure::Rejected),
        (401, Failure::InvalidKey),
        (402, Failure::NoAccess),
        (403, Failure::NoAccess),
        (404, Failure::Rejected),
        (408, Failure::TimedOut),
        (429, Failure::RateLimited),
        (500, Failure::Unreachable),
        (503, Failure::Unreachable),
        (504, Failure::TimedOut),
        (200, Failure::Unreadable),
    ];
    for service in services() {
        for (status, failure) in status {
            let message = shown(ask(&service, &reply(status, "SECRET")).await);
            assert_eq!(message, failure.message(&service), "{status}");
            assert!(!message.contains("SECRET") && !message.contains("test-key"));
        }
        let garbled = reply(200, answer(&service, "no JSON but a SECRET"));
        assert_eq!(shown(ask(&service, &garbled).await), Failure::Unreadable.message(&service));
    }
    let bad_key = json!({"error": {"message": "API key not valid.", "details": [{"reason": "API_KEY_INVALID"}]}});
    assert_eq!(shown(ask(&Service::Gemini, &reply(400, bad_key)).await), Failure::InvalidKey.message(&Service::Gemini));
    let empty_account = json!({"error": {"message": "Your credit balance is too low"}});
    assert_eq!(shown(ask(&Service::Anthropic, &reply(400, empty_account)).await), Failure::NoAccess.message(&Service::Anthropic));
}

#[tokio::test]
async fn slow_services_time_out_and_can_be_cancelled() {
    let slow = provider(Service::Gemini, Reply::slow()).with_limit(Duration::from_millis(20));
    let result = slow.decide(&context(), &|_| {}, &CancellationToken::new()).await;
    assert_eq!(shown(result), Failure::TimedOut.message(&Service::Gemini));

    let cancel = CancellationToken::new();
    let (context, waiting) = (context(), provider(Service::OpenRouter, Reply::slow()));
    let decide = waiting.decide(&context, &|_| {}, &cancel);
    let (result, ()) = tokio::join!(decide, async { cancel.cancel() });
    assert!(matches!(result, Err(ProviderError::Cancelled)));

    let offline = provider(Service::OpenAi, Arc::new(Offline)).decide(&context, &|_| {}, &CancellationToken::new()).await;
    assert_eq!(shown(offline), Failure::Unreachable.message(&Service::OpenAi));
}

#[tokio::test]
async fn a_bad_model_name_never_becomes_part_of_an_address() {
    for model in ["../models/other", "gemini-4-neon?key=leak", "models/gemini-4-neon", "bad model"] {
        let transport = reply(200, "");
        let provider = ApiProvider::new(Service::Gemini, Some(model), Ok("test-key".into()), transport.clone());
        assert!(!provider.health_check().await.is_ready(), "{model}");
        let result = provider.decide(&context(), &|_| {}, &CancellationToken::new()).await;
        assert_eq!(shown(result), Failure::InvalidModel.message(&Service::Gemini));
        assert!(transport.requests.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn retired_models_are_replaced_and_unknown_ones_refused() {
    let go = |model| ApiProvider::new(Service::OpenCodeGo, Some(model), Ok("key".into()), reply(200, "")).capabilities();
    assert_eq!(go("kimi-k2.6").default_model, "kimi-k3");
    assert!(go("kimi-k3.1-pro").supports_images && !go("unknown").supports_images);
    let newer = ApiProvider::new(Service::OpenAi, Some("gpt-9"), Ok("key".into()), reply(200, "")).capabilities();
    assert!(newer.default_model == "gpt-9" && newer.available_models.contains(&"gpt-9".to_owned()));
}

#[tokio::test]
async fn a_key_is_checked_without_a_prompt() {
    let cases = [
        (Service::OpenRouter, "https://openrouter.ai/api/v1/key", json!({"data": {"label": "x"}})),
        (Service::Anthropic, "https://api.anthropic.com/v1/models?limit=1", json!({"data": []})),
        (Service::Gemini, "https://generativelanguage.googleapis.com/v1beta/models?pageSize=1", json!({"models": []})),
        (Service::OpenAi, "https://api.openai.com/v1/models", json!({"data": []})),
        (Service::OpenCodeGo, "https://opencode.ai/inference/go/v1/usage", json!({"usage": {"weekly": {"status": "ok"}}})),
    ];
    for (service, url, body) in cases {
        let transport = reply(200, body);
        verify_key(&service, "  test-key \n", transport.as_ref()).await.unwrap();
        let request = transport.only_request();
        assert_eq!((request.url.as_str(), request.body.is_none()), (url, true));
        assert!(request.headers.iter().any(|(_, value)| value.ends_with("test-key")));

        for body in ["{}", "null", "not json", r#"{"error":"denied"}"#, r#"{"data":"wrong","models":"wrong","usage":{}}"#] {
            let result = verify_key(&service, "test-key", reply(200, body).as_ref()).await;
            assert_eq!(shown(result), Failure::Unreachable.message(&service), "{body}");
        }
        let denied = verify_key(&service, "test-key", reply(401, "").as_ref()).await;
        assert_eq!(shown(denied), Failure::InvalidKey.message(&service));
    }
}

#[tokio::test]
async fn a_key_for_someone_else_is_not_sent() {
    for service in Service::HOSTED {
        for (key, owner) in [
            ("sk-or-1", Some(Service::OpenRouter)),
            ("sk-ant-1", Some(Service::Anthropic)),
            ("AIza1", Some(Service::Gemini)),
            ("sk-proj-1", Some(Service::OpenAi)),
            ("gsk_1", None),
            ("", None),
            (" \n", None),
            ("two words", None),
            ("key\r\nX-Injected: 1", None),
            ("k\u{e9}y", None),
        ] {
            let accepted = service.check_key(key).is_ok();
            assert_eq!(accepted, owner.as_ref() == Some(&service), "{key:?} for {service:?}");
        }
    }
}
