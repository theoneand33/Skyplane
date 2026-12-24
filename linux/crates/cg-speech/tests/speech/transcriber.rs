//! The tests with a real model need Moonshine, 189 MB: `skyplane-desktop voice download
//! moonshine-streaming-small`, or any folder with it in SKYPLANE_DESKTOP_MODELS_DIR.

use cg_speech::models::VoiceModel;
use cg_speech::transcriber::{SpeechError, Transcriber};
use cg_speech::wav;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

/// Public-domain recording, 11 s: "And so, my fellow Americans, ask not what your country can do for you…".
pub fn speech() -> Arc<[f32]> {
    wav::read(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/speech/jfk.wav")).unwrap().into()
}

fn moonshine() -> Transcriber {
    let folder = std::env::var_os("SKYPLANE_DESKTOP_MODELS_DIR")
        .expect("SKYPLANE_DESKTOP_MODELS_DIR names the folder with the voice models");
    Transcriber::new(PathBuf::from(folder), VoiceModel::find(Some("moonshine-streaming-small")))
}

#[tokio::test]
#[ignore = "needs a voice model"]
async fn a_recording_becomes_text() {
    let transcriber = moonshine();
    println!("runs on {}", transcriber.prepare().await.unwrap());
    let text = transcriber.transcribe(speech(), Vec::new(), &CancellationToken::new()).await.unwrap().to_lowercase();
    println!("{text}");
    for words in ["my fellow americans", "what your country can do for you", "what you can do for your country"] {
        assert!(text.contains(words), "{text}");
    }
}

#[tokio::test]
#[ignore = "needs a voice model"]
async fn a_stopped_clip_makes_way_for_the_next() {
    let transcriber = moonshine();
    transcriber.prepare().await.unwrap();
    let start = Instant::now();
    transcriber.transcribe(speech(), Vec::new(), &CancellationToken::new()).await.unwrap();
    let full = start.elapsed();

    let cancel = CancellationToken::new();
    let stop = async {
        tokio::time::sleep(full / 10).await;
        cancel.cancel();
    };
    let start = Instant::now();
    let (stopped, ()) = tokio::join!(transcriber.transcribe(speech(), Vec::new(), &cancel), stop);
    assert_eq!(stopped, Err(SpeechError::Cancelled));
    assert!(start.elapsed() < full / 2, "{:?} of {full:?}", start.elapsed());
    // A short clip, so most of the time would be spent waiting for the stopped one.
    transcriber.transcribe(speech()[..16_000].into(), Vec::new(), &CancellationToken::new()).await.unwrap();
    assert!(start.elapsed() < full, "{:?} of {full:?}", start.elapsed());
}

#[tokio::test]
#[ignore = "needs a voice model"]
async fn an_unloaded_model_comes_back() {
    let transcriber = moonshine();
    transcriber.prepare().await.unwrap();
    transcriber.unload().await;
    assert!(!transcriber.transcribe(speech(), Vec::new(), &CancellationToken::new()).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_missing_model_is_named_as_the_problem() {
    let folder = tempfile::tempdir().unwrap();
    let transcriber = Transcriber::new(folder.path().into(), VoiceModel::find(None));
    assert_eq!(transcriber.prepare().await, Err(SpeechError::ModelMissing));
    assert_eq!(transcriber.transcribe(speech(), Vec::new(), &CancellationToken::new()).await, Err(SpeechError::ModelMissing));
}

#[tokio::test]
async fn a_damaged_model_is_an_error() {
    let folder = tempfile::tempdir().unwrap();
    let model = VoiceModel::find(None);
    std::fs::write(model.path(folder.path()), "not a model").unwrap();
    let error = Transcriber::new(folder.path().into(), model).prepare().await.unwrap_err();
    assert!(matches!(error, SpeechError::Load { model: "Cohere 2", .. }), "{error:?}");
}

#[tokio::test]
async fn silence_and_long_recordings_are_refused() {
    let transcriber = Transcriber::new(PathBuf::new(), VoiceModel::find(None));
    for length in [0, 16_000 * 60 + 1] {
        let samples: Arc<[f32]> = vec![0.0; length].into();
        assert_eq!(transcriber.transcribe(samples, Vec::new(), &CancellationToken::new()).await, Err(SpeechError::Length));
    }
}

#[tokio::test]
async fn nothing_starts_after_a_cancel() {
    let transcriber = Arc::new(Transcriber::new(PathBuf::new(), VoiceModel::find(None)));
    let cancel = CancellationToken::new();
    cancel.cancel();
    let stopped =
        tokio::time::timeout(Duration::from_secs(1), transcriber.transcribe(speech(), Vec::new(), &cancel)).await.unwrap();
    assert_eq!(stopped, Err(SpeechError::Cancelled));
}

#[test]
fn recordings_are_mixed_to_one_channel_and_other_rates_refused() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("two.wav");
    let write = |rate| {
        let spec =
            hound::WavSpec { channels: 2, sample_rate: rate, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        let mut writer = hound::WavWriter::create(&file, spec).unwrap();
        for sample in [16_384_i16, 0, -16_384, -16_384] {
            writer.write_sample(sample).unwrap();
        }
        writer.finalize().unwrap();
    };
    write(16_000);
    assert_eq!(wav::read(&file).unwrap(), [0.25, -0.5]);
    write(44_100);
    assert!(matches!(wav::read(&file), Err(wav::WavError::Rate(44_100))));
}
