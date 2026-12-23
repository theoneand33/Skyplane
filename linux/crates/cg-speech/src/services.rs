//! The speech services: their addresses, and the shape of their questions and answers.

use reqwest::header::CONTENT_TYPE;
use reqwest::multipart::{Form, Part};
use reqwest::{Client, RequestBuilder, Url};
use serde_json::Value;

/// How a service wants to be asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Protocol {
    /// The format OpenAI introduced and many others copied.
    OpenAi,
    Deepgram,
    ElevenLabs,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Service {
    pub id: &'static str,
    /// What the user knows it by.
    pub name: String,
    /// What the paths of its requests are added to.
    pub address: String,
    /// The first one is the default.
    pub models: &'static [&'static str],
    pub needs_key: bool,
    protocol: Protocol,
    /// A free request that only works with a valid key.
    key_check: &'static str,
}

/// Why a service gave no text. The messages never contain anything the service sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    InvalidKey,
    NoAccess,
    RateLimited,
    TimedOut,
    Unreachable,
    /// Something is wrong at the service.
    Broken(u16),
    NotFound,
    Rejected(u16),
    Unreadable,
}

impl Failure {
    pub fn message(self, service: &str, model: &str) -> String {
        match self {
            Self::InvalidKey => format!("{service} does not accept the API key. Check it in Settings → Access."),
            Self::NoAccess => format!("The API key has no access to {model} at {service}, or not enough credit."),
            Self::RateLimited => format!("{service} allows no more requests for now. Wait a little, or choose another voice."),
            Self::TimedOut => format!("{service} did not answer in time. Try again."),
            Self::Unreachable => format!("Could not reach {service}. Check your connection and try again."),
            Self::Broken(status) => format!("{service} has a problem of its own (error {status}). Try again later."),
            Self::NotFound => {
                format!("{service} has no model {model}, or nothing at this address. Check both in Settings → Access.")
            }
            Self::Rejected(status) => {
                format!("{service} declined the request (error {status}). Check the model in Settings → Access.")
            }
            Self::Unreadable => format!("{service} gave an answer without a text. Try again."),
        }
    }
}

pub const OTHER: &str = "other";
/// Keys that show whose they are. This catches one pasted into the wrong field before it is sent to
/// the wrong company.
const KEY_OWNERS: [(&str, &str); 5] =
    [("sk-or-", "openrouter"), ("gsk_", "groq"), ("sk-proj-", "openai"), ("sk-ant-", "anthropic"), ("AIza", "gemini")];

impl Service {
    /// The services of companies, all of which need a key.
    pub fn hosted() -> [Self; 6] {
        let open_ai = |id, name: &str, address: &str, key_check, models| Self {
            id,
            name: name.into(),
            address: address.into(),
            models,
            needs_key: true,
            protocol: Protocol::OpenAi,
            key_check,
        };
        [
            open_ai("openai", "OpenAI", "https://api.openai.com/v1", "models", &["gpt-transcribe"]),
            open_ai("groq", "Groq", "https://api.groq.com/openai/v1", "models", &["whisper-large-v3-turbo", "whisper-large-v3"]),
            open_ai(
                "mistral",
                "Mistral",
                "https://api.mistral.ai/v1",
                "models",
                &["voxtral-mini-transcribe-latest", "voxtral-small-transcribe-latest"],
            ),
            open_ai(
                "openrouter",
                "OpenRouter",
                "https://openrouter.ai/api/v1",
                "key",
                &["openai/gpt-transcribe", "mistralai/voxtral-mini-transcribe-3-1", "openai/whisper-large-v3-turbo"],
            ),
            Self {
                protocol: Protocol::Deepgram,
                ..open_ai("deepgram", "Deepgram", "https://api.deepgram.com/v1", "auth/token", &["nova-3", "nova-2"])
            },
            Self {
                protocol: Protocol::ElevenLabs,
                ..open_ai("elevenlabs", "ElevenLabs", "https://api.elevenlabs.io/v1", "models", &["scribe_v3", "scribe_v2"])
            },
        ]
    }

    /// The name that most servers of this kind give their model, or that they ignore.
    pub const OTHER_MODEL: &str = "whisper-1";

    /// Any other server that copies OpenAI's `/audio/transcriptions`, by the address before that path.
    pub fn other(address: &str) -> Result<Self, String> {
        let address = address.trim().trim_end_matches('/');
        let address = address.strip_suffix("/audio/transcriptions").unwrap_or(address);
        let url = Url::parse(address).ok().filter(|url| matches!(url.scheme(), "http" | "https"));
        let url = url.ok_or("Enter an address such as http://localhost:8000/v1.")?;
        if !url.username().is_empty() || url.password().is_some() || url.query().is_some() || url.fragment().is_some() {
            return Err("Enter only the address, without a password, “?” or “#”.".into());
        }
        let host = url.host_str().unwrap_or_default();
        Ok(Self {
            id: OTHER,
            name: url.port().map_or_else(|| host.to_owned(), |port| format!("{host}:{port}")),
            // As it was understood, so that one server has one spelling.
            address: url.as_str().trim_end_matches('/').to_owned(),
            models: &[Self::OTHER_MODEL],
            needs_key: false,
            protocol: Protocol::OpenAi,
            key_check: "models",
        })
    }

    /// The name its key is stored under. A key belongs to the address it was entered for.
    pub fn key_name(&self) -> String {
        format!("voice-{} {}", self.id, self.address)
    }

    /// The key without surrounding space, unless it cannot be one for this service. `None` if there is none.
    pub(crate) fn key<'k>(&self, key: &'k str) -> Result<Option<&'k str>, Failure> {
        let key = key.trim();
        if key.is_empty() {
            return if self.needs_key { Err(Failure::InvalidKey) } else { Ok(None) };
        }
        let is_foreign = self.needs_key && KEY_OWNERS.iter().any(|(prefix, id)| key.starts_with(prefix) && *id != self.id);
        let is_printable = key.bytes().all(|byte| byte.is_ascii_graphic());
        if is_printable && !is_foreign { Ok(Some(key)) } else { Err(Failure::InvalidKey) }
    }

    fn authorized(&self, request: RequestBuilder, key: Option<&str>) -> RequestBuilder {
        let Some(key) = key else { return request };
        match self.protocol {
            Protocol::OpenAi => request.bearer_auth(key),
            Protocol::Deepgram => request.header("Authorization", format!("Token {key}")),
            Protocol::ElevenLabs => request.header("xi-api-key", key),
        }
    }

    pub(crate) fn check_request(&self, client: &Client, key: Option<&str>) -> RequestBuilder {
        self.authorized(client.get(format!("{}/{}", self.address, self.key_check)), key)
    }

    /// Where the sound goes.
    pub(crate) fn target(&self) -> String {
        let path = match self.protocol {
            Protocol::OpenAi => "audio/transcriptions",
            Protocol::Deepgram => "listen",
            Protocol::ElevenLabs => "speech-to-text",
        };
        format!("{}/{path}", self.address)
    }

    /// Asks for the text of a WAV recording.
    pub(crate) fn request(
        &self,
        client: &Client,
        key: Option<&str>,
        model: &str,
        recording: Vec<u8>,
    ) -> reqwest::Result<RequestBuilder> {
        const WAV: &str = "audio/wav";
        let model = model.to_owned();
        let post = client.post(self.target());
        let request = match self.protocol {
            Protocol::Deepgram => {
                // Its `detect_language` would be allowed to use another model than this one.
                let options = [("model", model.as_str()), ("language", "multi"), ("smart_format", "true")];
                let target = Url::parse_with_params(&self.target(), options).expect("a hosted service's address is valid");
                client.post(target).header(CONTENT_TYPE, WAV).body(recording)
            }
            Protocol::OpenAi | Protocol::ElevenLabs => {
                let form = Form::new().part("file", Part::bytes(recording).file_name("speech.wav").mime_str(WAV)?);
                post.multipart(if self.protocol == Protocol::OpenAi {
                    form.text("model", model)
                } else {
                    // Otherwise "(laughter)" would become an instruction.
                    form.text("model_id", model).text("tag_audio_events", "false")
                })
            }
        };
        Ok(self.authorized(request, key))
    }

    /// The text in a reply. Nothing was said if it is empty.
    pub(crate) fn text(&self, reply: &Value) -> Option<String> {
        let text = match self.protocol {
            Protocol::Deepgram => &reply["results"]["channels"][0]["alternatives"][0]["transcript"],
            Protocol::OpenAi | Protocol::ElevenLabs => &reply["text"],
        };
        text.as_str().map(|text| text.trim().to_owned())
    }
}

/// What the service means by a reply that is not a success.
pub(crate) fn failure(status: u16, reply: &Value) -> Failure {
    // Some use the same status for a wrong key and for an empty account.
    let says = |names: &[&str]| {
        let codes = ["/error/code", "/error/type", "/detail/code", "/detail/status", "/err_code"];
        let mut codes = codes.iter().filter_map(|path| reply.pointer(path)?.as_str());
        codes.any(|code| names.iter().any(|name| code.eq_ignore_ascii_case(name)))
    };
    match status {
        _ if says(&["insufficient_quota", "quota_exceeded", "missing_permissions", "insufficient_permissions"]) => {
            Failure::NoAccess
        }
        _ if says(&["model_not_found"]) => Failure::NotFound,
        401 => Failure::InvalidKey,
        402 | 403 => Failure::NoAccess,
        404 => Failure::NotFound,
        408 | 504 => Failure::TimedOut,
        429 => Failure::RateLimited,
        500.. => Failure::Broken(status),
        // Redirects are not followed.
        300..=399 => Failure::Unreachable,
        _ => Failure::Rejected(status),
    }
}
