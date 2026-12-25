use crate::world::{Setup as Scene, World, until};
use async_trait::async_trait;
use cg_core::assistant::{Assistant, Order, Setup, Signal, View};
use cg_core::ports::*;
use cg_core::vad::VadEvent;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use tokio::sync::{Notify, mpsc};
use tokio_util::sync::CancellationToken;

/// A microphone whose sound is made of numbers that stand for texts.
pub struct FakeVoice {
    ready: AtomicBool,
    broken: AtomicBool,
    /// Nobody knows yet whether it works.
    unchecked: AtomicBool,
    /// It wants only finished sentences.
    finished_only: AtomicBool,
    /// Why there is no text.
    failure: Mutex<Option<String>>,
    /// What the user is in the middle of saying.
    unfinished: Mutex<Option<Vec<f32>>>,
    events: Mutex<Option<mpsc::UnboundedSender<VoiceEvent>>>,
    texts: Mutex<Vec<String>>,
    transcriptions: AtomicUsize,
    cancelled: AtomicUsize,
    expected_ends: AtomicUsize,
    /// Holds back transcriptions while it is set.
    slow: AtomicBool,
    go_on: Notify,
}

impl FakeVoice {
    pub fn set_ready(&self, ready: bool) {
        self.ready.store(ready, SeqCst);
    }

    pub fn break_down(&self) {
        self.broken.store(true, SeqCst);
    }

    pub fn set_unchecked(&self) {
        self.unchecked.store(true, SeqCst);
    }

    pub fn take_only_finished(&self) {
        self.finished_only.store(true, SeqCst);
    }

    /// Every transcription ends with this from now on.
    pub fn fail(&self, reason: &str) {
        *self.failure.lock().unwrap() = Some(reason.into());
    }

    pub fn is_listening(&self) -> bool {
        self.events.lock().unwrap().is_some()
    }

    pub fn transcriptions(&self) -> usize {
        self.transcriptions.load(SeqCst)
    }

    pub fn cancelled(&self) -> usize {
        self.cancelled.load(SeqCst)
    }

    pub fn expected_ends(&self) -> usize {
        self.expected_ends.load(SeqCst)
    }

    pub fn hold(&self) {
        self.slow.store(true, SeqCst);
    }

    pub fn release(&self) {
        self.slow.store(false, SeqCst);
        self.go_on.notify_waiters();
    }

    pub fn send(&self, event: VoiceEvent) {
        self.events.lock().unwrap().as_ref().expect("the microphone is off").send(event).unwrap();
    }

    /// Sound that is transcribed as `text`.
    pub fn sound(&self, text: &str) -> Vec<f32> {
        let mut texts = self.texts.lock().unwrap();
        texts.push(text.into());
        vec![(texts.len() - 1) as f32]
    }

    pub fn starts_speaking(&self) {
        self.send(VoiceEvent::Speech(VadEvent::SpeechStarted));
    }

    pub fn is_saying(&self, text: &str) {
        self.starts_speaking();
        *self.unfinished.lock().unwrap() = Some(self.sound(text));
    }

    pub fn finishes(&self, samples: Vec<f32>) {
        let voice_end_ms = cg_core::clock::monotonic_ms();
        self.send(VoiceEvent::Speech(VadEvent::UtteranceCompleted { samples, voice_end_ms }));
    }
}

#[async_trait]
impl Voice for FakeVoice {
    fn problem(&self) -> Option<VoiceError> {
        (!self.ready.load(SeqCst)).then(|| VoiceError("No voice model.".into()))
    }

    fn is_ready(&self) -> bool {
        self.problem().is_none() && !self.unchecked.load(SeqCst)
    }

    fn takes_unfinished(&self) -> bool {
        !self.finished_only.load(SeqCst)
    }

    async fn listen(&self) -> Result<mpsc::UnboundedReceiver<VoiceEvent>, VoiceError> {
        if self.broken.load(SeqCst) {
            return Err(VoiceError("No microphone.".into()));
        }
        let (sender, receiver) = mpsc::unbounded_channel();
        *self.events.lock().unwrap() = Some(sender);
        Ok(receiver)
    }

    fn stop_listening(&self) {
        *self.events.lock().unwrap() = None;
    }

    async fn finish_utterance(&self) -> bool {
        let unfinished = self.unfinished.lock().unwrap().take();
        unfinished.map(|samples| self.finishes(samples)).is_some()
    }

    fn expect_end(&self) {
        self.expected_ends.fetch_add(1, SeqCst);
    }

    fn set_assistant_busy(&self, _busy: bool) {}

    async fn transcribe(&self, samples: Arc<[f32]>, cancel: &CancellationToken) -> Result<String, VoiceError> {
        self.transcriptions.fetch_add(1, SeqCst);
        while self.slow.load(SeqCst) {
            tokio::select! {
                () = self.go_on.notified() => {}
                () = cancel.cancelled() => {
                    self.cancelled.fetch_add(1, SeqCst);
                    return Err(VoiceError("Cancelled".into()));
                }
            }
        }
        if let Some(reason) = self.failure.lock().unwrap().clone() {
            return Err(VoiceError(reason));
        }
        Ok(self.texts.lock().unwrap()[samples[0] as usize].clone())
    }
}

/// The desktop's permission dialog and session.
pub struct FakeDesktop {
    answers: Mutex<VecDeque<Result<(), SharingError>>>,
    log: Mutex<Vec<&'static str>>,
    happens: mpsc::UnboundedSender<SharingEvent>,
    events: tokio::sync::Mutex<mpsc::UnboundedReceiver<SharingEvent>>,
    look: Mutex<Option<Box<dyn Fn() -> usize + Send>>>,
    seen: AtomicUsize,
    is_shared: AtomicBool,
}

impl FakeDesktop {
    pub fn refuse_once(&self, reason: &str) {
        self.answers.lock().unwrap().push_back(Err(SharingError(reason.into())));
    }

    pub fn happens(&self, event: SharingEvent) {
        self.happens.send(event).unwrap();
    }

    pub fn log(&self) -> Vec<&'static str> {
        self.log.lock().unwrap().clone()
    }

    pub fn is_shared(&self) -> bool {
        self.is_shared.load(SeqCst)
    }

    pub fn stops(&self) -> usize {
        self.log().iter().filter(|entry| **entry == "stop").count()
    }

    /// Takes a look at something at the moment sharing ends.
    pub fn on_stop(&self, look: impl Fn() -> usize + Send + 'static) {
        *self.look.lock().unwrap() = Some(Box::new(look));
    }

    pub fn seen_at_stop(&self) -> usize {
        self.seen.load(SeqCst)
    }
}

#[async_trait]
impl Sharing for FakeDesktop {
    async fn start(&self) -> Result<(), SharingError> {
        self.log.lock().unwrap().push("start");
        let answer = self.answers.lock().unwrap().pop_front().unwrap_or(Ok(()));
        self.is_shared.store(answer.is_ok(), SeqCst);
        answer
    }

    async fn stop(&self) {
        if let Some(look) = &*self.look.lock().unwrap() {
            self.seen.store(look(), SeqCst);
        }
        self.is_shared.store(false, SeqCst);
        self.log.lock().unwrap().push("stop");
    }

    async fn event(&self) -> SharingEvent {
        self.events.lock().await.recv().await.unwrap()
    }
}

pub struct User {
    pub world: World,
    pub voice: Arc<FakeVoice>,
    pub desktop: Arc<FakeDesktop>,
    assistant: Assistant,
    orders: mpsc::UnboundedSender<Order>,
    shown: mpsc::UnboundedReceiver<Signal>,
    seen: Vec<Signal>,
}

/// Someone who lets Skyplane share the screen whenever it needs to.
pub fn user(scene: Scene) -> User {
    start(scene.with_api_key(), true)
}

/// Someone who wants to be asked each time.
pub fn careful_user(scene: Scene) -> User {
    start(scene.with_api_key(), false)
}

pub fn start(scene: Scene, remembers_sharing: bool) -> User {
    let world = scene.start();
    let voice = Arc::new(FakeVoice {
        ready: true.into(),
        broken: false.into(),
        unchecked: false.into(),
        finished_only: false.into(),
        failure: Mutex::default(),
        unfinished: Mutex::default(),
        events: Mutex::default(),
        texts: Mutex::default(),
        transcriptions: 0.into(),
        cancelled: 0.into(),
        expected_ends: AtomicUsize::new(0),
        slow: false.into(),
        go_on: Notify::new(),
    });
    let (happens, events) = mpsc::unbounded_channel();
    let desktop = Arc::new(FakeDesktop {
        answers: Mutex::default(),
        log: Mutex::default(),
        happens,
        events: events.into(),
        look: Mutex::default(),
        seen: 0.into(),
        is_shared: false.into(),
    });
    let setup = Setup {
        engine: world.engine.clone(),
        memory: world.memory.clone(),
        voice: voice.clone(),
        sharing: desktop.clone(),
        remembers_sharing,
        reviews_speech: false,
        page: None,
    };
    let (assistant, shown) = Assistant::start(setup);
    let orders = assistant.orders();
    User { world, voice, desktop, assistant, orders, shown, seen: Vec::new() }
}

impl User {
    pub fn order(&self, order: Order) {
        assert!(self.orders.send(order).is_ok(), "the assistant is gone");
    }

    pub fn view(&self) -> View {
        self.assistant.view().borrow().clone()
    }

    pub async fn view_until(&self, condition: impl Fn(&View) -> bool) -> View {
        until(|| condition(&self.view())).await;
        self.view()
    }

    /// Waits for a signal and keeps all that came before.
    pub async fn signal(&mut self, wanted: impl Fn(&Signal) -> bool) {
        let search = async {
            while let Some(signal) = self.shown.recv().await {
                let found = wanted(&signal);
                self.seen.push(signal);
                if found {
                    return;
                }
            }
        };
        tokio::time::timeout(std::time::Duration::from_secs(5), search).await.expect("the signal never came");
    }

    pub fn signals(&mut self) -> &[Signal] {
        while let Ok(signal) = self.shown.try_recv() {
            self.seen.push(signal);
        }
        &self.seen
    }

    pub async fn starts_listening(&self) {
        self.order(Order::ToggleVoice);
        self.view_until(|view| view.microphone == cg_core::assistant::Microphone::On).await;
    }

    pub fn says(&self, text: &str) {
        self.voice.starts_speaking();
        self.voice.finishes(self.voice.sound(text));
    }

    pub async fn close(self) -> (Arc<FakeDesktop>, World) {
        self.assistant.close().await;
        (self.desktop, self.world)
    }
}
