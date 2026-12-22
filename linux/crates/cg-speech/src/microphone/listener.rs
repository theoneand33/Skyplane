use cg_core::vad::{FRAME_SAMPLES, SAMPLE_RATE, VadEvent, VoiceDetector};

/// About 30 per second, enough for a smooth level display.
const LEVEL_INTERVAL_MS: f64 = 33.0;
const FRAME_MS: f64 = FRAME_SAMPLES as f64 * 1000.0 / SAMPLE_RATE as f64;

#[derive(Debug, Clone, PartialEq)]
pub enum VoiceEvent {
    /// The loudness, from 0 to 1.
    Level(f32),
    Speech(VadEvent),
    /// The sound system went away. Nothing more will be heard.
    Lost,
}

/// Cuts sound of any length into the detector's frames and reports what it finds.
#[derive(Default)]
pub struct Listener {
    detector: VoiceDetector,
    /// The start of a frame that is not complete yet.
    rest: Vec<f32>,
    last_level_at: Option<f64>,
}

impl Listener {
    pub fn set_assistant_busy(&mut self, busy: bool) {
        self.detector.assistant_busy = busy;
    }

    /// Takes in 16 kHz mono sound whose last sample was recorded at `now_ms`.
    pub fn hear(&mut self, samples: &[f32], now_ms: f64, report: &mut dyn FnMut(VoiceEvent)) {
        self.rest.extend_from_slice(samples);
        let sound = std::mem::take(&mut self.rest);
        let (frames, rest) = sound.as_chunks::<FRAME_SAMPLES>();
        self.rest = rest.to_vec();
        let mut peak = 0.0_f32;
        for (index, frame) in frames.iter().enumerate() {
            let at_ms = now_ms - (frames.len() - 1 - index) as f64 * FRAME_MS;
            let (level, found) = self.detector.process(frame, at_ms);
            peak = peak.max(level);
            found.into_iter().for_each(|event| report(VoiceEvent::Speech(event)));
        }
        if !frames.is_empty() && self.last_level_at.is_none_or(|at| now_ms - at >= LEVEL_INTERVAL_MS) {
            self.last_level_at = Some(now_ms);
            report(VoiceEvent::Level(peak));
        }
    }

    /// Ends the current utterance now, if there is one.
    pub fn finish(&mut self) -> Option<VoiceEvent> {
        if !self.detector.is_speaking() {
            return None;
        }
        let rest = std::mem::take(&mut self.rest);
        self.detector.finish(&rest).map(VoiceEvent::Speech)
    }
}
