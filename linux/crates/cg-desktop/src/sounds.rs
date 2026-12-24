//! Short sounds that say what Skyplane does, on the user's default device.

#[cfg(target_os = "macos")]
mod audio_queue;
#[cfg(target_os = "linux")]
mod pipewire;
#[cfg(target_os = "windows")]
mod wasapi;

#[cfg(target_os = "macos")]
use audio_queue::play;
#[cfg(target_os = "linux")]
use pipewire::play;
#[cfg(target_os = "windows")]
use wasapi::play;

use cg_core::assistant::Cue;
use std::f64::consts::PI;
use std::sync::{Arc, Mutex, PoisonError};

const RATE: u32 = 48_000;

/// Plays sounds, each on a thread of its own that ends with it.
#[derive(Clone, Default)]
pub struct Sounds {
    playing: Arc<Mutex<Vec<Cue>>>,
}

impl Sounds {
    /// Returns at once. Does nothing while the same sound is still playing.
    pub fn play(&self, cue: Cue) {
        let mut playing = self.lock();
        if playing.contains(&cue) {
            return;
        }
        let sounds = self.clone();
        let play = move || {
            if let Err(error) = play(samples(cue)) {
                eprintln!("A sound could not be played: {error}");
            }
            sounds.lock().retain(|other| *other != cue);
        };
        if std::thread::Builder::new().name("sound".into()).spawn(play).is_ok() {
            playing.push(cue);
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<Cue>> {
        self.playing.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The sound in mono at 48 kHz.
pub fn samples(cue: Cue) -> Vec<f32> {
    // Length, attack and decay, then the tones: pitch, delay and loudness. Times are in milliseconds.
    let (length, attack, decay, tones): (f64, f64, f64, &[(f64, f64, f64)]) = match cue {
        Cue::ListeningStarted => (140.0, 7.0, 2.3, &[(523.25, 0.0, 0.068), (784.0, 43.0, 0.052), (1046.5, 0.0, 0.009)]),
        Cue::ListeningStopped => (120.0, 6.0, 2.6, &[(698.46, 0.0, 0.055), (466.16, 37.0, 0.064)]),
        Cue::Clicked => (35.0, 1.0, 5.7, &[(960.0, 0.0, 0.074), (2120.0, 0.0, 0.042), (3190.0, 0.0, 0.014)]),
        Cue::Drawing => (160.0, 12.0, 2.0, &[(1046.5, 0.0, 0.035), (1568.0, 24.0, 0.026), (2096.0, 47.0, 0.013)]),
        Cue::Cancelled => (90.0, 3.0, 4.2, &[(174.61, 0.0, 0.088), (349.23, 0.0, 0.028), (520.0, 0.0, 0.01)]),
        Cue::Done => (140.0, 5.0, 2.7, &[(659.26, 0.0, 0.061), (987.77, 18.0, 0.04), (1318.51, 0.0, 0.01)]),
        Cue::Attention => (160.0, 8.0, 2.2, &[(587.33, 0.0, 0.055), (880.0, 55.0, 0.05), (1174.66, 0.0, 0.009)]),
    };
    let per_ms = f64::from(RATE) / 1000.0;
    let sample = |index: u32| {
        let now = f64::from(index) / per_ms;
        let tones = tones.iter().filter(|(_, delay, _)| now >= *delay).map(|(pitch, delay, loudness)| {
            let t = now - delay;
            let progress = t / (length - delay);
            // Every tone starts and ends at zero, so nothing clicks.
            let rise = 0.5 - 0.5 * (PI * (t / attack).min(1.0)).cos();
            let fall = (-decay * progress).exp() * (0.5 + 0.5 * (PI * progress).cos());
            loudness * rise * fall * (2.0 * PI * pitch * t / 1000.0).sin()
        });
        tones.sum::<f64>() as f32
    };
    (0..(length * per_ms) as u32).map(sample).collect()
}
