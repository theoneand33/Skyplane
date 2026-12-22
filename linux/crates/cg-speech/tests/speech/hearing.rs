use crate::transcriber::speech;
use cg_core::ports::VoiceEvent;
use cg_core::vad::VadEvent;
use cg_speech::microphone::Listener;

/// Plays `sound` to a new listener in pieces of `length` samples.
fn hear(sound: &[f32], length: usize) -> (Listener, Vec<VoiceEvent>) {
    let (mut listener, mut heard, mut played) = (Listener::default(), Vec::new(), 0);
    for piece in sound.chunks(length) {
        played += piece.len();
        listener.hear(piece, played as f64 / 16.0, &mut |event| heard.push(event));
    }
    (listener, heard)
}

fn speech_events(heard: Vec<VoiceEvent>) -> Vec<VadEvent> {
    heard.into_iter().filter_map(|event| if let VoiceEvent::Speech(event) = event { Some(event) } else { None }).collect()
}

#[test]
fn speech_is_found_however_the_sound_is_cut() {
    let mut sound = speech().to_vec();
    sound.extend([0.0; 16_000]);
    let whole = speech_events(hear(&sound, 160).1);
    let said = whole.iter().filter(|event| matches!(event, VadEvent::UtteranceCompleted { .. })).count();
    assert!(whole.contains(&VadEvent::SpeechStarted) && said >= 1, "nothing was heard");
    for length in [1, 37, 341, 5_000] {
        let clips = |events: &[VadEvent]| -> Vec<Vec<f32>> {
            events
                .iter()
                .filter_map(
                    |event| if let VadEvent::UtteranceCompleted { samples, .. } = event { Some(samples.clone()) } else { None },
                )
                .collect()
        };
        assert!(clips(&speech_events(hear(&sound, length).1)) == clips(&whole), "pieces of {length}");
    }
}

#[test]
fn the_time_of_the_last_voice_does_not_depend_on_the_pieces() {
    let mut sound = speech().to_vec();
    sound.extend([0.0; 16_000]);
    let ends = |length| -> Vec<i64> {
        let events = speech_events(hear(&sound, length).1);
        events
            .iter()
            .filter_map(|event| {
                if let VadEvent::UtteranceCompleted { voice_end_ms, .. } = event { Some(*voice_end_ms as i64) } else { None }
            })
            .collect()
    };
    assert_eq!(ends(160), ends(4_800));
}

#[test]
fn the_level_is_shown_at_most_thirty_times_a_second() {
    let (_, heard) = hear(&speech()[..32_000], 160);
    let levels: Vec<f32> =
        heard.iter().filter_map(|event| if let VoiceEvent::Level(level) = event { Some(*level) } else { None }).collect();
    assert!((40..=61).contains(&levels.len()), "{} in 2 s", levels.len());
    assert!(levels.iter().any(|level| *level > 0.3) && levels.iter().all(|level| (0.0..=1.0).contains(level)));
}

#[test]
fn an_utterance_can_be_ended_early() {
    let (mut listener, _) = hear(&speech()[..24_050], 24_050);
    let Some(VoiceEvent::Speech(VadEvent::UtteranceCompleted { samples, .. })) = listener.finish() else {
        panic!("speech was going on");
    };
    assert!(samples.len() > 8_000);
    assert!(listener.finish().is_none(), "it ends only once");
    assert!(Listener::default().finish().is_none());
}
