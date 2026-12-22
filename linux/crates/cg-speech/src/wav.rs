//! Reads recordings, for trying the recogniser without a microphone.

use cg_core::vad::SAMPLE_RATE;
use std::path::Path;

#[derive(Debug, thiserror::Error)]
pub enum WavError {
    #[error("The recording could not be read: {0}")]
    Unreadable(#[from] hound::Error),
    #[error("The recording must have {SAMPLE_RATE} samples per second, not {0}.")]
    Rate(u32),
}

/// The samples of a 16 kHz recording, its channels mixed into one.
pub fn read(file: &Path) -> Result<Vec<f32>, WavError> {
    let mut recording = hound::WavReader::open(file)?;
    let format = recording.spec();
    if format.sample_rate != SAMPLE_RATE {
        return Err(WavError::Rate(format.sample_rate));
    }
    let samples: Vec<f32> = match format.sample_format {
        hound::SampleFormat::Float => recording.samples::<f32>().collect::<Result<_, _>>()?,
        hound::SampleFormat::Int => {
            let scale = 1.0 / (1_i64 << (format.bits_per_sample - 1)) as f32;
            recording.samples::<i32>().map(|sample| Ok(sample? as f32 * scale)).collect::<Result<_, hound::Error>>()?
        }
    };
    let channels = usize::from(format.channels);
    Ok(samples.chunks_exact(channels).map(|frame| frame.iter().sum::<f32>() / channels as f32).collect())
}
