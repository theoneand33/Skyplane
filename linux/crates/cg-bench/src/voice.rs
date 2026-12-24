//! A recording instead of the microphone. The detector that finds its end is the real one, and for
//! the whole recording the speech recognition is too.

use crate::delays::{self, TRANSCRIPTION};
use async_trait::async_trait;
use cg_core::clock::monotonic_ms;
use cg_core::ports::{Voice, VoiceError, VoiceEvent};
use cg_core::vad::{FRAME_SAMPLES, VoiceDetector};
use cg_speech::models::{CATALOG, VoiceModel};
use cg_speech::transcriber::Transcriber;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

const FRAME: Duration = Duration::from_millis(10);
/// The smallest voice model, which the speech tests use too.
const VOICE_MODEL: &str = "moonshine-streaming-small";
/// The first phrase of the recording: "And so, my fellow Americans".
const PHRASE_SAMPLES: usize = 16_000 * 21 / 10;

/// The recording that the speech tests use.
pub fn recording() -> Vec<f32> {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../cg-speech/tests/speech/jfk.wav");
    cg_speech::wav::read(&file).expect("the recording of the speech tests")
}

/// Its first phrase, which is about as long as a command.
pub fn phrase() -> Vec<f32> {
    let mut samples = recording();
    samples.truncate(PHRASE_SAMPLES);
    samples
}

/// The real speech recognition, if `SKYPLANE_DESKTOP_MODELS_DIR` names a folder with [`VOICE_MODEL`].
pub fn recognizer() -> Option<Transcriber> {
    let folder = PathBuf::from(std::env::var_os("SKYPLANE_DESKTOP_MODELS_DIR")?);
    let model = VoiceModel::find(Some(VOICE_MODEL));
    model.is_installed(&folder).then(|| Transcriber::new(folder, model))
}

/// Every voice model in that folder, by its name.
pub fn recognizers() -> Vec<(&'static str, Transcriber)> {
    let Some(folder) = std::env::var_os("SKYPLANE_DESKTOP_MODELS_DIR").map(PathBuf::from) else { return Vec::new() };
    let installed = CATALOG.iter().filter(|model| model.is_installed(&folder));
    installed.map(|model| (model.short_name, Transcriber::new(folder.clone(), model))).collect()
}

/// The recording is a speech with long pauses, each of which would end an utterance. Someone who
/// dictates makes shorter ones.
fn without_long_pauses(samples: &[f32]) -> Vec<f32> {
    const QUIET: f32 = 0.05;
    const LONGEST: usize = 25;
    let mut quiet = 0;
    let is_kept = |frame: &&[f32; FRAME_SAMPLES]| {
        let loudness = (frame.iter().map(|sample| sample * sample).sum::<f32>() / FRAME_SAMPLES as f32).sqrt();
        quiet = if loudness < QUIET { quiet + 1 } else { 0 };
        quiet <= LONGEST
    };
    samples.as_chunks::<FRAME_SAMPLES>().0.iter().filter(is_kept).flatten().copied().collect()
}

pub struct Recorded {
    samples: Vec<f32>,
    words: Words,
    events: Mutex<Option<mpsc::UnboundedSender<VoiceEvent>>>,
    detector: Mutex<VoiceDetector>,
}

/// Where the text comes from.
enum Words {
    /// Fixed, after a fixed time.
    Given(String),
    Recognized(Transcriber),
}

impl Recorded {
    /// One phrase that is taken to say `text`.
    pub fn saying(text: &str) -> Self {
        Self { samples: phrase(), words: Words::Given(text.into()), events: Mutex::default(), detector: Mutex::default() }
    }

    /// One long utterance, understood by the real thing.
    pub async fn dictation() -> Self {
        let recognizer = recognizer().expect("SKYPLANE_DESKTOP_MODELS_DIR names the voice models");
        recognizer.prepare().await.expect("the voice model loads");
        let words = Words::Recognized(recognizer);
        Self { samples: without_long_pauses(&recording()), words, events: Mutex::default(), detector: Mutex::default() }
    }

    fn detector(&self) -> MutexGuard<'_, VoiceDetector> {
        self.detector.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Plays the recording, as fast as it was spoken, and then nothing.
    pub async fn speak(&self) {
        let events = self.events.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let Some(events) = events else { return };
        let mut samples = self.samples.clone();
        samples.resize(samples.len() + 16_000, 0.0);
        *self.detector() = VoiceDetector::default();
        let mut next = Instant::now();
        for frame in samples.as_chunks::<FRAME_SAMPLES>().0 {
            let (_, heard) = self.detector().process(frame, monotonic_ms());
            for event in heard {
                let _ = events.send(VoiceEvent::Speech(event));
            }
            next += FRAME;
            tokio::time::sleep_until(next).await;
        }
    }
}

#[async_trait]
impl Voice for Recorded {
    fn problem(&self) -> Option<VoiceError> {
        None
    }

    fn takes_unfinished(&self) -> bool {
        true
    }

    async fn listen(&self) -> Result<mpsc::UnboundedReceiver<VoiceEvent>, VoiceError> {
        let (events, heard) = mpsc::unbounded_channel();
        *self.events.lock().unwrap_or_else(PoisonError::into_inner) = Some(events);
        Ok(heard)
    }

    fn stop_listening(&self) {
        self.events.lock().unwrap_or_else(PoisonError::into_inner).take();
    }

    async fn finish_utterance(&self) -> bool {
        false
    }

    fn expect_end(&self) {
        self.detector().expect_end();
    }

    fn set_assistant_busy(&self, _: bool) {}

    async fn transcribe(&self, samples: Arc<[f32]>, cancel: &CancellationToken) -> Result<String, VoiceError> {
        match &self.words {
            Words::Given(text) => {
                let stopped = VoiceError("Stopped".into());
                cancel.run_until_cancelled(delays::take(TRANSCRIPTION)).await.map(|()| text.clone()).ok_or(stopped)
            }
            Words::Recognized(recognizer) => {
                recognizer.transcribe(samples, Vec::new(), cancel).await.map_err(|error| VoiceError(error.to_string()))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cg_core::vad::VadEvent;

    fn utterances(mut samples: Vec<f32>) -> Vec<usize> {
        samples.resize(samples.len() + 16_000, 0.0);
        let mut detector = VoiceDetector::default();
        let frames = samples.as_chunks::<FRAME_SAMPLES>().0.iter().enumerate();
        let events = frames.flat_map(|(index, frame)| detector.process(frame, index as f64 * 10.0).1);
        let length = |event| if let VadEvent::UtteranceCompleted { samples, .. } = event { Some(samples.len()) } else { None };
        events.filter_map(length).collect()
    }

    #[test]
    fn each_recording_is_one_utterance() {
        assert_eq!(utterances(phrase()).len(), 1);
        let dictated = utterances(without_long_pauses(&recording()));
        assert!(dictated.len() == 1 && dictated[0] > 7 * 16_000, "{dictated:?} samples");
    }
}
