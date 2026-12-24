//! The microphone of this computer, and whoever turns its speech into text, as the assistant's hearing.

use crate::microphone::Microphone;
use crate::recognizer::Recognizer;
use async_trait::async_trait;
use cg_core::memory::MemoryStore;
use cg_core::ports::{Voice, VoiceError, VoiceEvent};
use cg_core::vocabulary;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

pub struct LocalVoice {
    recognizer: Mutex<Arc<dyn Recognizer>>,
    microphone: Mutex<Option<Arc<Microphone>>>,
    assistant_is_busy: AtomicBool,
    memory: Arc<MemoryStore>,
}

impl LocalVoice {
    /// `memory` holds the user's words, which are put right whoever the recognizer is.
    pub fn new(recognizer: Arc<dyn Recognizer>, memory: Arc<MemoryStore>) -> Self {
        Self {
            recognizer: Mutex::new(recognizer),
            microphone: Mutex::default(),
            assistant_is_busy: AtomicBool::default(),
            memory,
        }
    }

    /// Uses another recognizer from the next clip on.
    pub fn select(&self, recognizer: Arc<dyn Recognizer>) {
        *lock(&self.recognizer) = recognizer;
    }

    pub fn recognizer(&self) -> Arc<dyn Recognizer> {
        lock(&self.recognizer).clone()
    }

    fn microphone(&self) -> Option<Arc<Microphone>> {
        lock(&self.microphone).clone()
    }
}

#[async_trait]
impl Voice for LocalVoice {
    fn problem(&self) -> Option<VoiceError> {
        self.recognizer().problem()
    }

    fn is_ready(&self) -> bool {
        self.recognizer().is_ready()
    }

    fn takes_unfinished(&self) -> bool {
        self.recognizer().takes_unfinished()
    }

    async fn listen(&self) -> Result<mpsc::UnboundedReceiver<VoiceEvent>, VoiceError> {
        let recognizer = self.recognizer();
        recognizer.check().await?;
        let (events, heard) = mpsc::unbounded_channel();
        let microphone = Microphone::open(events).await.map_err(|error| VoiceError(error.to_string()))?;
        microphone.set_assistant_busy(self.assistant_is_busy.load(Ordering::Relaxed));
        *lock(&self.microphone) = Some(Arc::new(microphone));
        // Ready by the time the first sentence ends. If it fails, that sentence reports why.
        tokio::spawn(async move { recognizer.prepare().await });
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

    fn expect_end(&self) {
        if let Some(microphone) = self.microphone() {
            microphone.expect_end();
        }
    }

    fn set_assistant_busy(&self, busy: bool) {
        self.assistant_is_busy.store(busy, Ordering::Relaxed);
        if let Some(microphone) = self.microphone() {
            microphone.set_assistant_busy(busy);
        }
    }

    async fn transcribe(&self, samples: Arc<[f32]>, cancel: &CancellationToken) -> Result<String, VoiceError> {
        let text = self.recognizer().transcribe(samples, cancel).await?;
        Ok(vocabulary::correct(&text, &vocabulary::all(&self.memory).unwrap_or_default()))
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
