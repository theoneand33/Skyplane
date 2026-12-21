//! Finds spoken utterances in 16 kHz mono audio, frame by frame.
//!
//! Four cues keep room noise, fans and key clicks from holding an utterance open, while a natural
//! pause of up to about half a second never splits one:
//! 1. a speech-band filter (about 220 Hz to 3.4 kHz),
//! 2. pitch periodicity by autocorrelation, with the zero-crossing rate,
//! 3. the speaker's loudness, learned only from clearly voiced frames,
//! 4. a short confirmation before speech resumes, and a time limit without clear speech.

pub const SAMPLE_RATE: u32 = 16_000;
/// Samples in one 10 ms analysis frame.
pub const FRAME_SAMPLES: usize = 160;
/// Audio kept from before the detected start, 300 ms.
const LEAD_IN_SAMPLES: usize = 4_800;
/// Longest utterance, 25 s.
pub const MAX_UTTERANCE_SAMPLES: usize = 400_000;
/// Silence kept at the end of an utterance for the recogniser, 200 ms.
const TAIL_SAMPLES: usize = 3_200;

const HIGH_PASS: f32 = 0.918;
const LOW_PASS: f32 = 0.57;
const INITIAL_NOISE_FLOOR: f32 = 0.0025;
const NOISE_FLOOR: (f32, f32) = (0.0008, 0.090);
const MIN_START_THRESHOLD: f32 = 0.011;
const MIN_HOLD_THRESHOLD: f32 = 0.007;

/// Frames of evidence that turn a candidate into speech. Interrupting the busy assistant takes more.
struct Trigger {
    voiced: usize,
    consecutive: usize,
    strong: usize,
}
const TRIGGER: Trigger = Trigger { voiced: 12, consecutive: 7, strong: 4 };
const BUSY_TRIGGER: Trigger = Trigger { voiced: 22, consecutive: 12, strong: 7 };
/// Silence that drops an unconfirmed candidate.
const ABORT_SILENCE_FRAMES: usize = 18;
/// Longest unconfirmed candidate.
const ABORT_FRAMES: usize = 80;

/// Utterances up to this long are short commands and end after a shorter silence.
const SHORT_SPEECH_FRAMES: usize = 220;
const SHORT_ENDPOINT_FRAMES: usize = 42;
const LONG_ENDPOINT_FRAMES: usize = 56;
/// Frames without clear speech that end an utterance even when noise fills them.
const MAX_WEAK_FRAMES: usize = 75;
/// Frames of speech that cancel a running end-of-speech countdown.
const RESUME_FRAMES: usize = 5;
/// Equal to the kept tail, so a candidate is exactly what the finished utterance will hold.
const CANDIDATE_SILENCE_FRAMES: usize = TAIL_SAMPLES / FRAME_SAMPLES;

const PREVIEW_INTERVAL_FRAMES: usize = 95;
const MAX_PREVIEW_SILENCE_FRAMES: usize = 2;
const MAX_PREVIEW_WEAK_FRAMES: usize = 25;
/// Frames over which the quietest one is taken as the room noise during speech.
const NOISE_WINDOW_FRAMES: usize = 30;

/// Pitch periods from 320 Hz to 85 Hz, in samples.
const PITCH_LAGS: std::ops::RangeInclusive<usize> = 50..=188;
const PITCH_HISTORY: usize = 400;

#[derive(Debug, Clone, PartialEq)]
pub enum VadEvent {
    SpeechStarted,
    /// The utterance so far, for a live transcript.
    Preview(Vec<f32>),
    /// The speaker went quiet. If they stay quiet, `UtteranceCompleted` carries exactly these
    /// samples, so work on them can start early.
    EndpointCandidate(Vec<f32>),
    /// Speech resumed; anything derived from the last candidate is obsolete.
    EndpointCandidateRevoked,
    UtteranceCompleted {
        samples: Vec<f32>,
        voice_end_ms: f64,
    },
}

/// The state of the current utterance.
#[derive(Debug, Default)]
struct Utterance {
    samples: Vec<f32>,
    /// Whether the candidate is confirmed as speech.
    triggered: bool,
    frames: usize,
    voiced_frames: usize,
    strong_frames: usize,
    consecutive_voiced: usize,
    longest_voiced: usize,
    silence_frames: usize,
    /// Voiced frames seen since the silence began.
    resume_frames: usize,
    frames_since_strong: usize,
    speaker_energy: f32,
    last_preview_frame: usize,
    last_voice: Mark,
    last_strong_voice: Mark,
    candidate_open: bool,
    window_min_energy: f32,
    window_frames: usize,
}

/// Where in the utterance, and when, something was last heard.
#[derive(Debug, Default, Clone, Copy)]
struct Mark {
    samples: usize,
    at_ms: f64,
}

#[derive(Debug, Default)]
struct Filter {
    prev_input: f32,
    prev_high: f32,
    prev_low: f32,
    history: Vec<f32>,
}

struct Features {
    energy: f32,
    /// Share of the frame's energy inside the speech band.
    band_ratio: f32,
    zero_crossings: f32,
    periodicity: f32,
}

#[derive(Debug)]
pub struct VoiceDetector {
    /// Set while the assistant talks or acts, so only clear speech interrupts it.
    pub assistant_busy: bool,
    noise_floor: f32,
    lead_in: Vec<f32>,
    filter: Filter,
    utterance: Option<Utterance>,
}

impl Default for VoiceDetector {
    fn default() -> Self {
        Self {
            assistant_busy: false,
            noise_floor: INITIAL_NOISE_FLOOR,
            lead_in: Vec::new(),
            filter: Filter::default(),
            utterance: None,
        }
    }
}

impl VoiceDetector {
    /// Processes one frame of [`FRAME_SAMPLES`] samples. Returns the loudness for a level meter,
    /// from 0 to 1, and what happened.
    pub fn process(&mut self, frame: &[f32], at_ms: f64) -> (f32, Vec<VadEvent>) {
        let f = self.filter.features(frame);
        let level = (f.energy * 10.0).clamp(0.0, 1.0);
        let periodic = f.periodicity >= 0.32;
        let speech_like = f.band_ratio >= 0.28 && (periodic || f.zero_crossings <= 0.26);
        let fricative = f.band_ratio >= 0.35 && f.zero_crossings <= 0.44;
        let boost = if self.assistant_busy { 1.45 } else { 1.0 };
        let start_threshold = MIN_START_THRESHOLD.max(self.noise_floor * 2.8 + 0.0045) * boost;

        let mut u = match self.utterance.take() {
            Some(mut u) => {
                let room = MAX_UTTERANCE_SAMPLES - u.samples.len();
                u.samples.extend_from_slice(&frame[..frame.len().min(room)]);
                u
            }
            None => {
                self.lead_in.extend_from_slice(frame);
                self.lead_in.drain(..self.lead_in.len().saturating_sub(LEAD_IN_SAMPLES));
                if f.energy < start_threshold || !speech_like {
                    self.track_idle_noise(f.energy);
                    return (level, Vec::new());
                }
                let samples = std::mem::take(&mut self.lead_in);
                let here = Mark { samples: samples.len(), at_ms };
                Utterance {
                    samples,
                    speaker_energy: f.energy,
                    last_voice: here,
                    last_strong_voice: here,
                    window_min_energy: f.energy,
                    ..Utterance::default()
                }
            }
        };

        u.frames += 1;
        // The hold threshold uses the noise floor from before this frame, as the start one does.
        let hold_threshold = MIN_HOLD_THRESHOLD.max(self.noise_floor * 1.9 + 0.0028).max((u.speaker_energy * 0.30).min(0.045));
        self.track_speech_noise(&mut u, f.energy, periodic);

        let here = Mark { samples: u.samples.len(), at_ms };
        let strong = f.energy >= start_threshold.max(u.speaker_energy * 0.36) && speech_like;
        if strong {
            // Loudness rises quickly and falls slowly, and noise never lowers it.
            let rate = if f.energy > u.speaker_energy { 0.35 } else { 0.004 };
            u.speaker_energy += (f.energy - u.speaker_energy) * rate;
            u.frames_since_strong = 0;
            u.last_strong_voice = here;
        } else {
            u.frames_since_strong += 1;
        }

        // A soft consonant continues a word but does not start one.
        if f.energy >= hold_threshold && (speech_like || (u.silence_frames == 0 && fricative)) {
            u.hear_voice(strong, speech_like, here);
        } else {
            u.consecutive_voiced = 0;
            u.resume_frames = 0;
            u.silence_frames += 1;
        }

        let mut events = Vec::new();
        if !u.triggered {
            if u.meets(if self.assistant_busy { &BUSY_TRIGGER } else { &TRIGGER }) {
                u.triggered = true;
                events.push(VadEvent::SpeechStarted);
            } else if u.silence_frames >= ABORT_SILENCE_FRAMES || u.frames >= ABORT_FRAMES || u.is_full() {
                // Not speech after all; its end may still be the lead-in of the next candidate.
                self.lead_in = u.samples.split_off(u.samples.len().saturating_sub(LEAD_IN_SAMPLES));
                return (level, events);
            }
        }

        if u.wants_preview() {
            u.last_preview_frame = u.frames;
            events.push(VadEvent::Preview(u.samples.clone()));
        }

        if u.candidate_open && u.silence_frames == 0 {
            u.candidate_open = false;
            events.push(VadEvent::EndpointCandidateRevoked);
        } else if u.becomes_candidate() {
            u.candidate_open = true;
            events.push(VadEvent::EndpointCandidate(u.trimmed(u.last_voice)));
        }

        let silent = u.triggered && u.silence_frames >= u.endpoint_frames();
        let only_noise = u.triggered && u.frames_since_strong >= MAX_WEAK_FRAMES;
        if silent || only_noise || u.is_full() {
            let end = if only_noise && !silent { u.last_strong_voice } else { u.last_voice };
            events.extend(u.complete(end));
        } else {
            self.utterance = Some(u);
        }
        (level, events)
    }

    /// Ends the current utterance now, for example when the user releases the talk key. `extra` is
    /// audio shorter than a frame that has not been processed.
    pub fn finish(&mut self, extra: &[f32]) -> Option<VadEvent> {
        let mut u = self.utterance.take()?;
        let room = MAX_UTTERANCE_SAMPLES - u.samples.len();
        u.samples.extend_from_slice(&extra[..extra.len().min(room)]);
        let end = u.last_voice;
        u.complete(end)
    }

    /// Whether an utterance has been confirmed and is still running.
    pub fn is_speaking(&self) -> bool {
        self.utterance.as_ref().is_some_and(|u| u.triggered)
    }

    /// Follows the room noise up and down between utterances.
    fn track_idle_noise(&mut self, energy: f32) {
        let rate = if energy < self.noise_floor { 0.08 } else { 0.035 };
        self.move_noise_floor(energy, rate);
    }

    /// Raises the noise floor during an utterance, but only from frames without pitch: a long
    /// sentence without a pause must not count as noise.
    fn track_speech_noise(&mut self, u: &mut Utterance, energy: f32, periodic: bool) {
        if !periodic {
            u.window_min_energy = u.window_min_energy.min(energy);
            u.window_frames += 1;
        }
        if u.window_frames >= NOISE_WINDOW_FRAMES {
            if u.window_min_energy > self.noise_floor * 1.20 {
                self.move_noise_floor(u.window_min_energy, 0.45);
            }
            u.window_min_energy = f32::MAX;
            u.window_frames = 0;
        }
    }

    fn move_noise_floor(&mut self, towards: f32, rate: f32) {
        self.noise_floor = (self.noise_floor + (towards - self.noise_floor) * rate).clamp(NOISE_FLOOR.0, NOISE_FLOOR.1);
    }
}

impl Utterance {
    fn hear_voice(&mut self, strong: bool, speech_like: bool, here: Mark) {
        self.voiced_frames += 1;
        self.strong_frames += usize::from(strong);
        self.consecutive_voiced += 1;
        self.longest_voiced = self.longest_voiced.max(self.consecutive_voiced);
        if self.silence_frames > 0 {
            // One click or cough must not restart the countdown.
            self.resume_frames = if speech_like { self.resume_frames + 1 } else { 0 };
            if self.resume_frames < RESUME_FRAMES {
                self.silence_frames += 1;
                return;
            }
            self.silence_frames = 0;
            self.resume_frames = 0;
        }
        self.last_voice = here;
    }

    fn meets(&self, trigger: &Trigger) -> bool {
        self.voiced_frames >= trigger.voiced && self.longest_voiced >= trigger.consecutive && self.strong_frames >= trigger.strong
    }

    fn is_full(&self) -> bool {
        self.samples.len() >= MAX_UTTERANCE_SAMPLES
    }

    fn wants_preview(&self) -> bool {
        self.triggered
            && self.frames - self.last_preview_frame >= PREVIEW_INTERVAL_FRAMES
            && self.silence_frames < MAX_PREVIEW_SILENCE_FRAMES
            && self.frames_since_strong < MAX_PREVIEW_WEAK_FRAMES
    }

    /// Whether the silence is now long enough to expect the end, and the end will come from
    /// silence: the time limit without clear speech trims elsewhere.
    fn becomes_candidate(&self) -> bool {
        self.triggered
            && !self.candidate_open
            && self.silence_frames == CANDIDATE_SILENCE_FRAMES
            && self.frames_since_strong + self.frames_until_endpoint() <= MAX_WEAK_FRAMES
            && !self.is_full()
    }

    fn endpoint_frames(&self) -> usize {
        if self.frames <= SHORT_SPEECH_FRAMES { SHORT_ENDPOINT_FRAMES } else { LONG_ENDPOINT_FRAMES }
    }

    /// Frames of further silence until the utterance ends. It can outgrow the short limit first.
    fn frames_until_endpoint(&self) -> usize {
        let to_short = SHORT_ENDPOINT_FRAMES.saturating_sub(self.silence_frames);
        if self.frames + to_short <= SHORT_SPEECH_FRAMES {
            to_short
        } else {
            LONG_ENDPOINT_FRAMES.saturating_sub(self.silence_frames)
        }
    }

    fn trimmed(&self, end: Mark) -> Vec<f32> {
        self.samples[..self.samples.len().min(end.samples + TAIL_SAMPLES)].to_vec()
    }

    fn complete(self, end: Mark) -> Option<VadEvent> {
        self.triggered.then(|| VadEvent::UtteranceCompleted { samples: self.trimmed(end), voice_end_ms: end.at_ms })
    }
}

impl Filter {
    fn features(&mut self, frame: &[f32]) -> Features {
        let (mut raw, mut band, mut crossings) = (0.0, 0.0, 0);
        for sample in frame {
            let x = if sample.is_finite() { *sample } else { 0.0 };
            let high = HIGH_PASS * (self.prev_high + x - self.prev_input);
            let low = self.prev_low + LOW_PASS * (high - self.prev_low);
            crossings += usize::from((low >= 0.0) != (self.prev_low >= 0.0));
            raw += x * x;
            band += low * low;
            (self.prev_input, self.prev_high, self.prev_low) = (x, high, low);
            self.history.push(low);
        }
        self.history.drain(..self.history.len().saturating_sub(PITCH_HISTORY));

        let count = frame.len().max(1) as f32;
        let (raw, energy) = ((raw / count).sqrt(), (band / count).sqrt());
        Features {
            energy,
            band_ratio: if raw > 1e-6 { (energy / raw).min(1.0) } else { 0.0 },
            zero_crossings: crossings as f32 / count,
            periodicity: self.periodicity(energy),
        }
    }

    /// Best normalised autocorrelation of the last frame over the range of human pitch. Every
    /// second sample and every third lag are enough and keep a frame at about 10 µs.
    fn periodicity(&self, energy: f32) -> f32 {
        let Some(start) = self.history.len().checked_sub(FRAME_SAMPLES).filter(|s| *s >= *PITCH_LAGS.end()) else { return 0.0 };
        if energy <= 0.0055 {
            return 0.0;
        }
        let window = &self.history[start..];
        let reference: f32 = window.iter().step_by(2).map(|s| s * s).sum();
        PITCH_LAGS
            .step_by(3)
            .map(|lag| {
                let shifted = &self.history[start - lag..];
                let (dot, power) =
                    window.iter().zip(shifted).step_by(2).fold((0.0, 0.0), |(d, p), (a, b)| (d + a * b, p + b * b));
                let scale = (reference * power).sqrt();
                if scale > 1e-7 { dot / scale } else { 0.0 }
            })
            .fold(0.0, f32::max)
            .min(1.0)
    }
}
