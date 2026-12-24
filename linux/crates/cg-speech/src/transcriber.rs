//! Turns speech into text with transcribe.cpp.

use crate::models::VoiceModel;
use cg_core::vad::SAMPLE_RATE;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;
use transcribe_cpp::{
    Backend, CancelToken, DeviceType, Feature, Model, ModelOptions, RunOptions, Session, SessionOptions, devices,
    disable_logging, init_backends_default,
};

const MAX_SAMPLES: usize = SAMPLE_RATE as usize * 60;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SpeechError {
    #[error("Voice model missing. Download one in the settings.")]
    ModelMissing,
    #[error("Could not load the local {model} model: {reason}")]
    Load { model: &'static str, reason: String },
    #[error("Audio is empty or too long.")]
    Length,
    #[error("{model} could not transcribe the audio: {reason}")]
    Failed { model: &'static str, reason: String },
    #[error("Transcription was stopped.")]
    Cancelled,
}

/// One voice model, loaded when it is first needed. It handles one clip at a time; others wait.
pub struct Transcriber {
    folder: PathBuf,
    state: Arc<Mutex<State>>,
}

struct State {
    model: &'static VoiceModel,
    session: Option<Session>,
}

impl Transcriber {
    /// `folder` is where the voice models are.
    pub fn new(folder: PathBuf, model: &'static VoiceModel) -> Self {
        Self { folder, state: Arc::new(Mutex::new(State { model, session: None })) }
    }

    /// Loads the model ahead of the first clip. Returns what it runs on, such as `CPU`.
    pub async fn prepare(&self) -> Result<String, SpeechError> {
        self.with_session(&CancellationToken::new(), |session, _| Ok(session.model().backend())).await
    }

    /// Frees the model's memory. The next clip loads it again.
    pub async fn unload(&self) {
        self.state.lock().await.session = None;
    }

    /// The text spoken in 16 kHz mono audio of up to a minute. `vocabulary` holds words that may be in it, the
    /// most important first. Not every model can use them.
    pub async fn transcribe(
        &self,
        samples: Arc<[f32]>,
        vocabulary: Vec<String>,
        cancel: &CancellationToken,
    ) -> Result<String, SpeechError> {
        if samples.is_empty() || samples.len() > MAX_SAMPLES {
            return Err(SpeechError::Length);
        }
        let stop = CancelToken::new();
        let stopper = stop.clone();
        let work = self.with_session(cancel, move |session, model| {
            session.set_cancel_token(&stop);
            let vocabulary = if session.model().supports(Feature::Vocabulary) { vocabulary } else { Vec::new() };
            let options = RunOptions { vocabulary, ..RunOptions::default() };
            let result = session.run(&samples, &options);
            match result {
                Ok(transcript) => Ok(transcript.text.trim().to_owned()),
                Err(transcribe_cpp::Error::Aborted { .. }) => Err(SpeechError::Cancelled),
                Err(error) => Err(SpeechError::Failed { model, reason: error.to_string() }),
            }
        });
        tokio::pin!(work);
        tokio::select! {
            biased;
            () = cancel.cancelled() => {
                stopper.cancel();
                Err(SpeechError::Cancelled)
            }
            text = &mut work => text,
        }
    }

    /// Runs `work` away from the async threads. Waiting for the model ends with `cancel`.
    async fn with_session<T: Send + 'static>(
        &self,
        cancel: &CancellationToken,
        work: impl FnOnce(&mut Session, &'static str) -> Result<T, SpeechError> + Send + 'static,
    ) -> Result<T, SpeechError> {
        let mut state = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(SpeechError::Cancelled),
            state = self.state.clone().lock_owned() => state,
        };
        let folder = self.folder.clone();
        let name = state.model.short_name;
        let done = tokio::task::spawn_blocking(move || {
            let model = state.model;
            let mut session = match state.session.take() {
                Some(session) => session,
                None => load(model, &folder)?,
            };
            let result = work(&mut session, name);
            state.session = Some(session);
            result
        });
        done.await.unwrap_or_else(|error| Err(SpeechError::Failed { model: name, reason: error.to_string() }))
    }
}

fn load(model: &'static VoiceModel, folder: &std::path::Path) -> Result<Session, SpeechError> {
    if !model.is_installed(folder) {
        return Err(SpeechError::ModelMissing);
    }
    let failed = |reason: String| SpeechError::Load { model: model.short_name, reason };
    // Finds the ready-made library's CPU and GPU parts. This may happen only once per process.
    static BACKENDS: OnceLock<Result<(), String>> = OnceLock::new();
    let prepare = || {
        // Its diagnostics would go to the standard error of whatever program this runs in.
        disable_logging();
        init_backends_default().map_err(|error| error.to_string())
    };
    BACKENDS.get_or_init(prepare).clone().map_err(failed)?;
    let place = ModelOptions { backend: fastest_backend(), ..ModelOptions::default() };
    let threads = SessionOptions { n_threads: threads(), ..SessionOptions::default() };
    let session = Model::load_with(model.path(folder), &place).and_then(|model| model.session_with(&threads));
    session.map_err(|error| failed(error.to_string()))
}

/// A graphics card of its own, or else the processor. Vulkan on the graphics inside a processor took two to
/// three times as long as the processor itself.
fn fastest_backend() -> Backend {
    let has_card = devices().iter().any(|device| device.device_type == DeviceType::Gpu);
    if has_card { Backend::Auto } else { Backend::Cpu }
}

/// Half of the processor. The threads wait for each other at every step, so with one on each core any other
/// program that runs holds up all of them, and a clip takes four times as long.
fn threads() -> i32 {
    const MOST: usize = 8;
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    (cores / 2).clamp(1, MOST) as i32
}
