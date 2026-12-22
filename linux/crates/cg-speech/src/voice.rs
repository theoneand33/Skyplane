//! The microphone and a local voice model as the assistant's hearing.

use crate::microphone::Microphone;
use crate::models::VoiceModel;
use crate::transcriber::Transcriber;
use async_trait::async_trait;
use cg_core::ports::{Voice, VoiceError, VoiceEvent};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

pub struct LocalVoice {
    folder: PathBuf,
    model: Mutex<&'static VoiceModel>,
    transcriber: Arc<Transcriber>,
    microphone: Mutex<Option<Arc<Microphone>>>,
    assistant_is_busy: AtomicBool,
}

impl LocalVoice {
    /// `folder` is where the voice models are.
    pub fn new(folder: PathBuf, model: &'static VoiceModel) -> Self {
        Self {
            transcriber: Arc::new(Transcriber::new(folder.clone(), model)),
            folder,
            model: Mutex::new(model),
            microphone: Mutex::default(),
            assistant_is_busy: AtomicBool::default(),
        }
    }

    /// Uses another model from the next clip on.
    pub fn select(&self, model: &'static VoiceModel) {
        *lock(&self.model) = model;
    }

    async fn transcriber(&self) -> &Arc<Transcriber> {
        let model = *lock(&self.model);
        self.transcriber.select(model).await;
        &self.transcriber
    }

    fn microphone(&self) -> Option<Arc<Microphone>> {
        lock(&self.microphone).clone()
    }
}

#[async_trait]
impl Voice for LocalVoice {
    fn is_ready(&self) -> bool {
        lock(&self.model).is_installed(&self.folder)
    }

    async fn listen(&self) -> Result<mpsc::UnboundedReceiver<VoiceEvent>, VoiceError> {
        let (events, heard) = mpsc::unbounded_channel();
        let microphone = Microphone::open(events).await.map_err(|error| VoiceError(error.to_string()))?;
        microphone.set_assistant_busy(self.assistant_is_busy.load(Ordering::Relaxed));
        *lock(&self.microphone) = Some(Arc::new(microphone));
        // Ready by the time the first sentence ends. If it fails, that sentence reports why.
        let transcriber = self.transcriber().await.clone();
        tokio::spawn(async move { transcriber.prepare().await });
        Ok(heard)
    }

    fn stop_listening(&self) {
        lock(&self.microphone).take();
    }

    async fn finish_utterance(&self) -> bool {
        match self.microphone() {
            Some(microphone) => microphone.finish().await,
            None => false,
        }
    }

    fn set_assistant_busy(&self, busy: bool) {
        self.assistant_is_busy.store(busy, Ordering::Relaxed);
        if let Some(microphone) = self.microphone() {
            microphone.set_assistant_busy(busy);
        }
    }

    async fn transcribe(&self, samples: Arc<[f32]>, cancel: &CancellationToken) -> Result<String, VoiceError> {
        self.transcriber().await.transcribe(samples, cancel).await.map_err(|error| VoiceError(error.to_string()))
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
