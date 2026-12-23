//! What differs between the services: addresses, headers, and the shape of questions and answers.

use super::transport::{Request, Response};
use crate::cli::Question;
use crate::decision::Answer;
use crate::prompt;
use base64::prelude::{BASE64_STANDARD, Engine};
use cg_core::models::TokenUsage;
use serde_json::{Value, json};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Service {
    OpenRouter,
    Anthropic,
    Gemini,
    OpenAi,
    OpenCodeGo,
    /// An OpenAI-compatible server the user runs, such as Ollama or LM Studio, by its base address.
    Local(String),
}

/// Why a service gave no usable answer. The messages never contain anything the service sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    InvalidKey,
    NoAccess,
    RateLimited,
    TimedOut,
    Unreachable,
    InvalidModel,
    Rejected,
    Unreadable,
}

impl Failure {
    pub fn message(self, service: &Service) -> String {
        let name = service.name();
        match self {
            Self::InvalidKey => format!("Check your {name} API key."),
            Self::NoAccess => format!("This {name} API key does not have access or enough credits."),
            Self::RateLimited => format!("{name} rate limit reached. Try again later."),
            Self::TimedOut => format!("{name} timed out. Check your connection and try again."),
            Self::Unreachable => format!("Could not reach {name}. Check your connection and try again."),
            Self::InvalidModel => format!("Choose a valid {name} vision model."),
            Self::Rejected => format!("{name} declined the request. Check your model and account."),
            Self::Unreadable => format!("{name} returned an unreadable response. Try again."),
        }
    }
}

impl Service {
    /// The services of other companies, all of which need a key.
    pub const HOSTED: [Self; 5] = [Self::OpenRouter, Self::Anthropic, Self::Gemini, Self::OpenAi, Self::OpenCodeGo];

    /// The provider's id, which is also the name its key is stored under.
    pub fn id(&self) -> &'static str {
        match self {
            Self::OpenRouter => "openrouter-api",
            Self::Anthropic => "anthropic-api",
            Self::Gemini => "gemini-api",
            Self::OpenAi => "openai-api",
            Self::OpenCodeGo => "opencode-go",
            Self::Local(_) => "local-openai-compatible",
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            Self::OpenRouter => "OpenRouter",
            Self::Anthropic => "Anthropic Claude",
            Self::Gemini => "Google Gemini",
            Self::OpenAi => "OpenAI",
            Self::OpenCodeGo => "OpenCode Go",
            Self::Local(_) => "local model server",
        }
    }

    /// Models that accept pictures. The first one is the default.
    pub fn models(&self) -> &'static [&'static str] {
        match self {
            Self::OpenRouter => &[
                "anthropic/claude-sonnet-5.5",
                "google/gemini-4-neon",
                "openai/gpt-6.3-astra",
                "google/gemini-3.5-flash",
                "anthropic/claude-opus-5.6",
            ],
            Self::Anthropic => &["claude-sonnet-5-5", "claude-haiku-5-5", "claude-opus-5-6", "claude-sonnet-4-6"],
            Self::Gemini => &["gemini-4-neon", "gemini-4-hydrogen", "gemini-4-carbon", "gemini-3.5-flash"],
            Self::OpenAi => &["gpt-4.1", "gpt-4.1-mini", "gpt-4o", "gpt-4o-mini"],
            Self::OpenCodeGo => &["kimi-k3", "deepseek-v4.1-flash", "kimi-k3.1-pro", "glm-5.4", "minimax-m4"],
            Self::Local(_) => &["llava"],
        }
    }

    /// The model to use for a saved choice.
    pub(super) fn model(&self, chosen: Option<&str>) -> String {
        let default = self.models()[0];
        match chosen.map(str::trim).filter(|model| !model.is_empty()) {
            // Retired by OpenCode; the default replaces them.
            Some("kimi-k2.6" | "kimi-k2.7-code") if *self == Self::OpenCodeGo => default.into(),
            chosen => chosen.unwrap_or(default).into(),
        }
    }

    pub(super) fn accepts_model(&self, model: &str) -> bool {
        match self {
            // The model's name becomes part of the address.
            Self::Gemini => {
                !model.contains("..")
                    && model.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_'))
            }
            Self::OpenCodeGo => self.models().contains(&model),
            _ => true,
        }
    }

    /// The key without surrounding space, unless it cannot be one for this service. This catches a
    /// key pasted into the wrong field before it is sent to the wrong company.
    pub fn check_key<'k>(&self, key: &'k str) -> Result<&'k str, Failure> {
        let key = key.trim();
        let owner =
            [("sk-or-", Self::OpenRouter), ("sk-ant-", Self::Anthropic), ("AIza", Self::Gemini), ("sk-proj-", Self::OpenAi)];
        let foreign = owner.iter().any(|(prefix, owner)| key.starts_with(prefix) && owner != self);
        let printable = !key.is_empty() && key.bytes().all(|byte| byte.is_ascii_graphic());
        if printable && !foreign { Ok(key) } else { Err(Failure::InvalidKey) }
    }

    fn headers(&self, key: &str) -> Vec<(&'static str, String)> {
        match self {
            Self::Anthropic => vec![("x-api-key", key.into()), ("anthropic-version", "2023-06-01".into())],
            Self::Gemini => vec![("x-goog-api-key", key.into())],
            Self::OpenRouter => vec![
                ("Authorization", format!("Bearer {key}")),
                ("HTTP-Referer", "https://github.com/theoneand33/cloudglide".into()),
                ("X-Title", "Skyplane".into()),
            ],
            Self::Local(_) if key.is_empty() => Vec::new(),
            Self::OpenAi | Self::OpenCodeGo | Self::Local(_) => vec![("Authorization", format!("Bearer {key}"))],
        }
    }

    /// A free request that only works with a valid key.
    pub(super) fn key_check(&self, key: &str) -> Request {
        let url = match self {
            Self::OpenRouter => "https://openrouter.ai/api/v1/key".into(),
            Self::Anthropic => "https://api.anthropic.com/v1/models?limit=1".into(),
            Self::Gemini => "https://generativelanguage.googleapis.com/v1beta/models?pageSize=1".into(),
            Self::OpenAi => "https://api.openai.com/v1/models".into(),
            Self::OpenCodeGo => "https://opencode.ai/inference/go/v1/usage".into(),
            Self::Local(base) => format!("{}/models", base.trim_end_matches('/')),
        };
        Request { url, headers: self.headers(key), body: None }
    }

    /// Whether the reply to [`Service::key_check`] is one the service gives to a valid key.
    pub(super) fn confirms_key(&self, reply: &Value) -> bool {
        match self {
            Self::OpenRouter => reply["data"].is_object(),
            Self::Gemini => reply["models"].is_array(),
            Self::OpenCodeGo => {
                ["rolling", "weekly", "monthly"].iter().any(|period| reply["usage"][period]["status"].is_string())
            }
            Self::Anthropic | Self::OpenAi | Self::Local(_) => reply["data"].is_array(),
        }
    }

    /// `conversation` stays the same for one task, so that the service can reuse what it has read.
    pub(super) fn question(&self, key: &str, model: &str, question: &Question, conversation: &str) -> Request {
        let picture = (!question.jpeg.is_empty()).then(|| BASE64_STANDARD.encode(&question.jpeg));
        let text = &question.text;
        let mut headers = self.headers(key);
        let (url, body) = match self {
            Self::Anthropic => {
                let source =
                    |data| json!({"type": "image", "source": {"type": "base64", "media_type": "image/jpeg", "data": data}});
                let content: Vec<_> = picture.map(source).into_iter().chain([json!({"type": "text", "text": text})]).collect();
                let messages = json!([{"role": "user", "content": content}]);
                let body = json!({"model": model, "max_tokens": 2048, "system": *prompt::INSTRUCTIONS, "messages": messages});
                ("https://api.anthropic.com/v1/messages".into(), body)
            }
            Self::Gemini => {
                let inline = |data| json!({"inlineData": {"mimeType": "image/jpeg", "data": data}});
                let parts: Vec<_> = [json!({"text": text})].into_iter().chain(picture.map(inline)).collect();
                let body = json!({
                    "systemInstruction": {"parts": [{"text": *prompt::INSTRUCTIONS}]},
                    "contents": [{"role": "user", "parts": parts}],
                    "generationConfig": {"responseMimeType": "application/json"},
                });
                (format!("https://generativelanguage.googleapis.com/v1beta/models/{model}:generateContent"), body)
            }
            Self::OpenRouter | Self::OpenCodeGo => {
                let url = if *self == Self::OpenRouter {
                    "https://openrouter.ai/api/v1/chat/completions"
                } else {
                    headers.push(("x-opencode-session", conversation.into()));
                    "https://opencode.ai/inference/go/openai/v1/chat/completions"
                };
                (url.into(), chat(model, text, picture, json!({"stream": false})))
            }
            Self::OpenAi | Self::Local(_) => {
                let base = if let Self::Local(base) = self { base.trim_end_matches('/') } else { "https://api.openai.com/v1" };
                let extra = json!({"temperature": 0.1, "response_format": {"type": "json_object"}});
                let mut body = chat(model, text, picture, extra);
                // Small text and exact positions need the full picture.
                if let Some(image) = body.pointer_mut("/messages/1/content/1/image_url") {
                    image["detail"] = json!("high");
                }
                (format!("{base}/chat/completions"), body)
            }
        };
        Request { url, headers, body: Some(body) }
    }

    /// The model's text, without its thoughts: those must never become actions.
    pub(super) fn answer(&self, reply: &Value) -> Option<Answer> {
        let (content, usage) = match self {
            Self::Anthropic => (&reply["content"], &reply["usage"]),
            Self::Gemini => (&reply["candidates"][0]["content"]["parts"], &reply["usageMetadata"]),
            _ => (&reply["choices"][0]["message"]["content"], &reply["usage"]),
        };
        let is_answer = |part: &&Value| part["thought"] != true && part["type"].as_str().is_none_or(|kind| kind == "text");
        let text = match content {
            Value::String(text) => text.clone(),
            Value::Array(parts) => parts.iter().filter(is_answer).filter_map(|part| part["text"].as_str()).collect(),
            _ => return None,
        };
        let [input, cached, output] = match self {
            Self::Anthropic => ["/input_tokens", "/cache_read_input_tokens", "/output_tokens"],
            Self::Gemini => ["/promptTokenCount", "/cachedContentTokenCount", "/candidatesTokenCount"],
            _ => ["/prompt_tokens", "/prompt_tokens_details/cached_tokens", "/completion_tokens"],
        }
        .map(|field| usage.pointer(field).and_then(Value::as_u64).unwrap_or(0));
        let usage = usage.is_object().then(|| TokenUsage {
            input_tokens: input,
            cached_input_tokens: cached,
            output_tokens: output,
            estimated_cost_usd: usage["cost"].as_f64(),
        });
        (!text.trim().is_empty()).then_some(Answer { text, usage })
    }

    pub(super) fn failure(&self, response: &Response) -> Option<Failure> {
        let error = || serde_json::from_slice::<Value>(&response.body).unwrap_or_default()["error"].take();
        Some(match response.status {
            200..300 => return None,
            400 | 403 if *self == Self::Gemini && is_invalid_gemini_key(&error()) => Failure::InvalidKey,
            400 if *self == Self::Anthropic && is_low_balance(&error()) => Failure::NoAccess,
            401 => Failure::InvalidKey,
            402 | 403 => Failure::NoAccess,
            408 | 504 => Failure::TimedOut,
            429 => Failure::RateLimited,
            // Redirects are not followed.
            300..400 | 500.. => Failure::Unreachable,
            _ => Failure::Rejected,
        })
    }
}

/// A question in the format OpenAI introduced and many others copied.
fn chat(model: &str, text: &str, picture: Option<String>, extra: Value) -> Value {
    let image = |data| json!({"type": "image_url", "image_url": {"url": format!("data:image/jpeg;base64,{data}")}});
    let content: Vec<_> = [json!({"type": "text", "text": text})].into_iter().chain(picture.map(image)).collect();
    let mut body = extra;
    body["model"] = json!(model);
    body["messages"] = json!([{"role": "system", "content": *prompt::INSTRUCTIONS}, {"role": "user", "content": content}]);
    body
}

fn is_invalid_gemini_key(error: &Value) -> bool {
    let details = error["details"].as_array();
    details.is_some_and(|details| details.iter().any(|detail| detail["reason"] == "API_KEY_INVALID"))
        || message(error).contains("api key not valid")
}

/// Anthropic reports an empty account as a bad request.
fn is_low_balance(error: &Value) -> bool {
    let message = message(error);
    message.contains("credit balance") || message.contains("insufficient credit")
}

fn message(error: &Value) -> String {
    error["message"].as_str().unwrap_or_default().to_lowercase()
}
