//! Recordings: read to try the recognizer without a microphone, and made for those who take files.

use cg_core::vad::SAMPLE_RATE;
use std::io::Cursor;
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

/// The samples as a recording with 16 bits per sample.
pub fn encode(samples: &[f32]) -> Result<Vec<u8>, WavError> {
    let format =
        hound::WavSpec { channels: 1, sample_rate: SAMPLE_RATE, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut file = Cursor::new(Vec::new());
    let mut recording = hound::WavWriter::new(&mut file, format)?;
    for sample in samples {
        recording.write_sample((sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16)?;
    }
    recording.finalize()?;
    Ok(file.into_inner())
}
