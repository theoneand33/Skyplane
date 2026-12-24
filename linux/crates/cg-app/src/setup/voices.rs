//! Everyone who can turn speech into text, as the setup needs them.

use crate::folders;
use crate::settings::Settings;
use async_trait::async_trait;
use cg_core::memory::MemoryStore;
use cg_providers::keys::KeyStore;
use cg_speech::download::download;
use cg_speech::models::VoiceModel;
use cg_speech::online::{Online, client, verify_key};
use cg_speech::recognizer::{Local, NoServer, Recognizer};
use cg_speech::services::{OTHER, Service};
use cg_speech::superwhisper::{Mode, Superwhisper};
use cg_speech::voice::LocalVoice;
use reqwest::Client;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

pub const SUPERWHISPER: &str = "superwhisper";

/// Receives the share that has arrived, from 0 to 1.
pub type Progress = Box<dyn Fn(f32) + Send + Sync>;

/// Who turns speech into text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    Local(&'static VoiceModel),
    Superwhisper,
    Service {
        service: Service,
        model: String,
    },
    /// The user's own server, before they have entered its address.
    NoServer,
}

impl Choice {
    /// What the settings say, or the default voice model.
    pub fn of(settings: &Settings) -> Self {
        let id = settings.voice.as_deref();
        // On macOS its command does not return the text.
        if id == Some(SUPERWHISPER) && cfg!(target_os = "linux") {
            return Self::Superwhisper;
        }
        let service = if id == Some(OTHER) {
            let address = settings.voice_address.as_deref();
            match address.and_then(|address| Service::other(address).ok()) {
                Some(service) => service,
                None => return Self::NoServer,
            }
        } else {
            match Service::hosted().into_iter().find(|service| Some(service.id) == id) {
                Some(service) => service,
                None => return Self::Local(VoiceModel::find(id)),
            }
        };
        let model = settings.voice_models.get(service.id).cloned();
        Self::Service { model: model.unwrap_or_else(|| service.models[0].into()), service }
    }

    pub fn id(&self) -> &'static str {
        match self {
            Self::Local(model) => model.id,
            Self::Superwhisper => SUPERWHISPER,
            Self::Service { service, .. } => service.id,
            Self::NoServer => OTHER,
        }
    }
}

/// Errors are in words for the user.
#[async_trait]
pub trait Voices: Send + Sync {
    fn is_installed(&self, model: &VoiceModel) -> bool;
    fn has_superwhisper(&self) -> bool;
    /// `None` if it does not say.
    async fn superwhisper_mode(&self) -> Option<Mode>;
    /// Uses this one from now on.
    fn select(&self, choice: &Choice);
    /// Whether the selected one can be used. `false` if the user still has to provide something.
    async fn check(&self) -> Result<bool, String>;
    /// Stores a key that works. Without one it tries the key it has, if any.
    async fn connect(&self, service: &Service, key: &str) -> Result<(), String>;
    /// Forgets the key.
    async fn disconnect(&self, service: &Service) -> Result<(), String>;
    /// Dropping it stops the download. The next one goes on from there.
    async fn download(&self, model: &'static VoiceModel, progress: Progress) -> Result<(), String>;
}

/// The voices of this computer and the services.
pub struct AllVoices {
    voice: Arc<LocalVoice>,
    superwhisper: Superwhisper,
    keys: Arc<dyn KeyStore>,
    memory: Arc<MemoryStore>,
    client: Client,
}

impl AllVoices {
    /// `memory` holds the words that the user says and voice models do not know.
    pub fn new(keys: Arc<dyn KeyStore>, memory: Arc<MemoryStore>, choice: &Choice) -> reqwest::Result<Self> {
        let (superwhisper, client) = (Superwhisper::default(), client()?);
        let voice = Arc::new(LocalVoice::new(recognizer(choice, &superwhisper, &keys, &memory, &client), memory.clone()));
        Ok(Self { voice, superwhisper, keys, memory, client })
    }

    /// The microphone, whose speech goes to the selected one.
    pub fn voice(&self) -> Arc<LocalVoice> {
        self.voice.clone()
    }
}

fn recognizer(
    choice: &Choice,
    superwhisper: &Superwhisper,
    keys: &Arc<dyn KeyStore>,
    memory: &Arc<MemoryStore>,
    client: &Client,
) -> Arc<dyn Recognizer> {
    match choice {
        Choice::Local(model) => Arc::new(Local::new(folders::models(), model, memory.clone())),
        Choice::Superwhisper => Arc::new(superwhisper.clone()),
        Choice::Service { service, model } => Arc::new(Online::new(service.clone(), model.clone(), keys.clone(), client.clone())),
        Choice::NoServer => Arc::new(NoServer),
    }
}

#[async_trait]
impl Voices for AllVoices {
    fn is_installed(&self, model: &VoiceModel) -> bool {
        model.is_installed(&folders::models())
    }

    fn has_superwhisper(&self) -> bool {
        cfg!(target_os = "linux") && self.superwhisper.is_installed()
    }

    async fn superwhisper_mode(&self) -> Option<Mode> {
        self.superwhisper.mode().await
    }

    fn select(&self, choice: &Choice) {
        self.voice.select(recognizer(choice, &self.superwhisper, &self.keys, &self.memory, &self.client));
    }

    async fn check(&self) -> Result<bool, String> {
        let recognizer = self.voice.recognizer();
        match recognizer.check().await {
            Ok(()) => Ok(true),
            Err(_) if recognizer.problem().is_some() => Ok(false),
            Err(error) => Err(error.0),
        }
    }

    async fn connect(&self, service: &Service, key: &str) -> Result<(), String> {
        let name = service.key_name();
        if key.trim().is_empty() {
            let stored = self.keys.load(&name).await.map_err(|error| error.to_string())?;
            return verify_key(service, &stored.unwrap_or_default(), &self.client).await.map_err(|error| error.0);
        }
        verify_key(service, key, &self.client).await.map_err(|error| error.0)?;
        self.keys.save(&name, key.trim()).await.map_err(|error| error.to_string())
    }

    async fn disconnect(&self, service: &Service) -> Result<(), String> {
        self.keys.delete(&service.key_name()).await.map_err(|error| error.to_string())
    }

    async fn download(&self, model: &'static VoiceModel, progress: Progress) -> Result<(), String> {
        let path = model.path(&folders::models());
        let report = move |share: f64| progress(share as f32);
        download(&model.source, &path, &CancellationToken::new(), report).await.map_err(|error| error.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cg_providers::keys::KeyError;
    use std::collections::HashMap;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::Mutex;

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

    /// The address of a server that accepts only the key "good".
    fn server() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/v1", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for connection in listener.incoming() {
                let (mut connection, mut request) = (connection.unwrap(), [0; 4096]);
                let length = connection.read(&mut request).unwrap();
                let is_good = String::from_utf8_lossy(&request[..length]).contains("Bearer good\r\n");
                let status = if is_good { "200 OK" } else { "401 Unauthorized" };
                write!(connection, "HTTP/1.1 {status}\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}").unwrap();
            }
        });
        address
    }

    #[tokio::test]
    async fn only_a_key_that_works_is_kept_and_only_for_its_address() {
        let keys = Arc::new(Keys::default());
        let service = Service::other(&server()).unwrap();
        let choice = Choice::Service { service: service.clone(), model: "whisper-1".into() };
        let voices = AllVoices::new(keys.clone(), Arc::new(MemoryStore::in_memory().unwrap()), &choice).unwrap();
        assert!(voices.connect(&service, "bad").await.is_err());
        assert!(voices.connect(&service, "").await.is_err(), "it needs a key");
        assert!(keys.0.lock().unwrap().is_empty());
        voices.connect(&service, " good ").await.unwrap();
        assert_eq!(*keys.0.lock().unwrap(), HashMap::from([(service.key_name(), "good".to_owned())]));
        voices.connect(&service, "").await.expect("it has the key");
        let elsewhere = Service::other(&server()).unwrap();
        assert!(voices.connect(&elsewhere, "").await.is_err(), "the key is not for this address");
        voices.disconnect(&service).await.unwrap();
        assert!(keys.0.lock().unwrap().is_empty());
    }
}
