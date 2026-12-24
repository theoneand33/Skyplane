use cg_core::vad::{FRAME_SAMPLES, SAMPLE_RATE, VadEvent, VoiceDetector};

/// Builds test audio from a synthetic vowel (155 Hz with two formants) and white noise.
struct Audio {
    samples: Vec<f32>,
    seed: u64,
}

impl Audio {
    fn new() -> Self {
        Self { samples: Vec::new(), seed: 0x5EED_CAFE_1234_5678 }
    }

    fn noise(self, frames: usize, volume: f32) -> Self {
        self.speech(frames, 0.0, volume)
    }

    fn speech(mut self, frames: usize, voice: f32, noise: f32) -> Self {
        for _ in 0..frames * FRAME_SAMPLES {
            self.seed = self.seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            let random = ((self.seed >> 33) & 0xFFFF) as f32 / 32_768.0 - 1.0;
            let t = self.samples.len() as f32 / SAMPLE_RATE as f32;
            let tone = |hz: f32| (std::f32::consts::TAU * hz * t).sin();
            let vowel = tone(155.0) * 0.50 + tone(465.0) * 0.35 + tone(930.0) * 0.15;
            self.samples.push(vowel * voice + random * noise);
        }
        self
    }

    /// Everything detected, with the time in milliseconds at which it was.
    fn events(&self) -> Vec<(usize, VadEvent)> {
        let mut detector = VoiceDetector::default();
        let frames = self.samples.chunks(FRAME_SAMPLES).enumerate();
        frames.flat_map(|(i, frame)| detector.process(frame, i as f64 * 10.0).1.into_iter().map(move |e| (i * 10, e))).collect()
    }
}

fn completed(events: &[(usize, VadEvent)]) -> Vec<(usize, &Vec<f32>)> {
    events
        .iter()
        .filter_map(|(at, event)| match event {
            VadEvent::UtteranceCompleted { samples, .. } => Some((*at, samples)),
            _ => None,
        })
        .collect()
}

#[test]
fn louder_noise_after_speech_does_not_keep_it_open() {
    let events = Audio::new().noise(30, 0.015).speech(100, 0.14, 0.015).noise(160, 0.032).events();
    assert_eq!(events.iter().filter(|(_, e)| *e == VadEvent::SpeechStarted).count(), 1);
    let ended = completed(&events);
    assert!(
        ended.len() == 1 && ended[0].0 <= 2_150,
        "speech ended at 1300 ms, the utterance at {:?}",
        ended.first().map(|e| e.0)
    );
}

#[test]
fn a_key_click_does_not_restart_the_countdown() {
    let events = Audio::new().noise(20, 0.005).speech(90, 0.14, 0.005).noise(20, 0.005).noise(2, 0.25).noise(80, 0.005).events();
    let ended = completed(&events);
    assert!(
        ended.len() == 1 && ended[0].0 <= 1_650,
        "speech ended at 1100 ms, the utterance at {:?}",
        ended.first().map(|e| e.0)
    );
}

#[test]
fn a_natural_pause_does_not_split_a_sentence() {
    let events =
        Audio::new().noise(20, 0.004).speech(80, 0.13, 0.004).noise(28, 0.004).speech(80, 0.13, 0.004).noise(80, 0.004).events();
    let ended = completed(&events);
    assert_eq!(ended.len(), 1);
    let candidates: Vec<_> = events
        .iter()
        .filter_map(|(_, e)| match e {
            VadEvent::EndpointCandidate(samples) => Some(Some(samples)),
            VadEvent::EndpointCandidateRevoked => Some(None),
            _ => None,
        })
        .collect();
    assert_eq!(
        candidates,
        [Some(candidates[0].unwrap()), None, Some(ended[0].1)],
        "the pause's candidate is withdrawn, the last one holds"
    );
}

#[test]
fn a_faint_end_of_the_last_word_is_kept() {
    // The "t" of "next" comes after a short silence and is much softer than the vowel.
    let faint =
        |frames| Audio::new().noise(20, 0.002).speech(80, 0.13, 0.002).noise(6, 0.002).noise(frames, 0.035).noise(80, 0.002);
    let whole = |frames| completed(&faint(frames).events())[0].1.len();
    assert!(whole(3) >= whole(0) + 6 * FRAME_SAMPLES, "{} and {} samples", whole(3), whole(0));
}

#[test]
fn an_utterance_ends_sooner_once_it_is_known_to_be_whole() {
    let audio = Audio::new().noise(20, 0.004).speech(80, 0.13, 0.004).noise(80, 0.004);
    let ends = |knows: bool| {
        let mut detector = VoiceDetector::default();
        for (i, frame) in audio.samples.chunks(FRAME_SAMPLES).enumerate() {
            for event in detector.process(frame, i as f64 * 10.0).1 {
                match event {
                    VadEvent::EndpointCandidate(_) if knows => detector.expect_end(),
                    VadEvent::UtteranceCompleted { .. } => return i,
                    _ => {}
                }
            }
        }
        panic!("it never ended")
    };
    assert!(ends(true) + 10 <= ends(false), "{} and {} frames", ends(true), ends(false));
}

#[test]
fn what_was_whole_is_not_when_the_speaker_goes_on() {
    let audio = Audio::new().noise(20, 0.004).speech(80, 0.13, 0.004).noise(20, 0.004).speech(80, 0.13, 0.004).noise(35, 0.004);
    let mut detector = VoiceDetector::default();
    let (mut is_first, mut ended) = (true, false);
    for (i, frame) in audio.samples.chunks(FRAME_SAMPLES).enumerate() {
        for event in detector.process(frame, i as f64 * 10.0).1 {
            match event {
                VadEvent::EndpointCandidate(_) if std::mem::take(&mut is_first) => detector.expect_end(),
                VadEvent::UtteranceCompleted { .. } => ended = true,
                _ => {}
            }
        }
    }
    assert!(!ended, "35 frames of silence ended it");
}

#[test]
fn noise_and_clicks_alone_are_not_speech() {
    let events = Audio::new().noise(100, 0.025).noise(2, 0.22).noise(120, 0.030).events();
    assert!(events.is_empty(), "{:?}", events.iter().map(|(at, _)| at).collect::<Vec<_>>());
}

#[test]
fn releasing_the_talk_key_ends_the_utterance() {
    let audio = Audio::new().noise(20, 0.004).speech(60, 0.13, 0.004);
    let mut detector = VoiceDetector::default();
    assert_eq!(detector.finish(&[]), None);
    for (i, frame) in audio.samples.chunks(FRAME_SAMPLES).enumerate() {
        detector.process(frame, i as f64 * 10.0);
    }
    assert!(detector.is_speaking());
    let Some(VadEvent::UtteranceCompleted { samples, voice_end_ms }) = detector.finish(&[0.0; 40]) else { panic!() };
    assert!(samples.len() > 60 * FRAME_SAMPLES && voice_end_ms >= 780.0, "{} samples, ended at {voice_end_ms}", samples.len());
    assert!(!detector.is_speaking());
}
