//! Speech services on the internet or on a server of the user's.

use crate::recognizer::{Recognizer, needs};
use crate::services::{Failure, Service, failure};
use crate::wav;
use async_trait::async_trait;
use cg_core::ports::VoiceError;
use cg_providers::keys::KeyStore;
use reqwest::{Client, RequestBuilder};
use serde_json::Value;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

const CONNECT_LIMIT: Duration = Duration::from_secs(10);
/// The longest sentence is 25 seconds, which are 800 kB.
const ANSWER_LIMIT: Duration = Duration::from_secs(30);
/// The user may stay silent for a while between two sentences. The connection is kept for as long.
const IDLE_LIMIT: Duration = Duration::from_secs(600);
const PING_INTERVAL: Duration = Duration::from_secs(30);

/// Makes the client for all services. It follows no redirects: one could take the sound and the key
/// to another host.
pub fn client() -> reqwest::Result<Client> {
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(CONNECT_LIMIT)
        .timeout(ANSWER_LIMIT)
        .pool_idle_timeout(IDLE_LIMIT)
        .http2_keep_alive_interval(PING_INTERVAL)
        .http2_keep_alive_while_idle(true)
        .user_agent(format!("Skyplane/{} ({})", env!("CARGO_PKG_VERSION"), cg_core::system::NAME))
        .build()
}

#[derive(Clone)]
enum Key {
    /// Nobody has looked yet, or the keyring did not answer.
    Unknown,
    Missing,
    /// `None` for a server that needs none.
    Known(Option<String>),
}

/// One service with one model.
pub struct Online {
    service: Service,
    model: String,
    keys: Arc<dyn KeyStore>,
    key: Mutex<Key>,
    client: Client,
}

impl Online {
    pub fn new(service: Service, model: String, keys: Arc<dyn KeyStore>, client: Client) -> Self {
        Self { service, model, keys, key: Mutex::new(Key::Unknown), client }
    }

    fn known_key(&self) -> Key {
        self.key.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn missing_key(&self) -> VoiceError {
        needs(&format!("Add your {} API key", self.service.name))
    }

    async fn key(&self) -> Result<Option<String>, VoiceError> {
        let mut key = self.known_key();
        if let Key::Unknown = key {
            let stored = self.keys.load(&self.service.key_name()).await.map_err(|error| VoiceError(error.to_string()))?;
            key = if stored.is_none() && self.service.needs_key { Key::Missing } else { Key::Known(stored) };
            *self.key.lock().unwrap_or_else(PoisonError::into_inner) = key.clone();
        }
        match key {
            Key::Known(key) => Ok(key),
            Key::Unknown | Key::Missing => Err(self.missing_key()),
        }
    }

    async fn ask(&self, samples: &[f32]) -> Result<String, VoiceError> {
        let key = self.key().await?;
        let recording = wav::encode(samples).map_err(|error| VoiceError(error.to_string()))?;
        let ask = async {
            let request = self.service.request(&self.client, key.as_deref(), &self.model, recording);
            let reply = send(request.map_err(|_| Failure::Unreachable)?).await?;
            self.service.text(&reply).ok_or(Failure::Unreadable)
        };
        ask.await.map_err(|failure| VoiceError(failure.message(&self.service.name, &self.model)))
    }
}

#[async_trait]
impl Recognizer for Online {
    fn problem(&self) -> Option<VoiceError> {
        matches!(self.known_key(), Key::Missing).then(|| self.missing_key())
    }

    fn is_ready(&self) -> bool {
        matches!(self.known_key(), Key::Known(_))
    }

    async fn check(&self) -> Result<(), VoiceError> {
        self.key().await.map(drop)
    }

    /// Opens the connection, which takes three trips to the service and back. This sends no key.
    async fn prepare(&self) {
        let _ = self.client.head(self.service.target()).send().await;
    }

    /// A service charges for every request, or allows only a few.
    fn takes_unfinished(&self) -> bool {
        false
    }

    async fn transcribe(&self, samples: Arc<[f32]>, cancel: &CancellationToken) -> Result<String, VoiceError> {
        cancel.run_until_cancelled(self.ask(&samples)).await.unwrap_or_else(|| Err(VoiceError("Stopped.".into())))
    }
}

/// Asks the service whether it takes this key. This sends no sound and costs nothing.
pub async fn verify_key(service: &Service, key: &str, client: &Client) -> Result<(), VoiceError> {
    let check = async {
        match send(service.check_request(client, service.key(key)?)).await {
            Err(failure @ (Failure::InvalidKey | Failure::Unreachable | Failure::TimedOut | Failure::Broken(_))) => Err(failure),
            // A key may be allowed to do nothing but transcribe, and a server need not list its models.
            _ => Ok(()),
        }
    };
    check.await.map_err(|failure| VoiceError(failure.message(&service.name, service.models[0])))
}

async fn send(request: RequestBuilder) -> Result<Value, Failure> {
    let lost = |error: reqwest::Error| if error.is_timeout() { Failure::TimedOut } else { Failure::Unreachable };
    let response = request.send().await.map_err(lost)?;
    let status = response.status();
    let body = response.bytes().await.map_err(lost)?;
    let reply = serde_json::from_slice(&body);
    if status.is_success() {
        reply.map_err(|_| Failure::Unreadable)
    } else {
        Err(failure(status.as_u16(), &reply.unwrap_or_default()))
    }
}
