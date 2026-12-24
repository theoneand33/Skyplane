use cg_core::assistant::Cue;
use cg_desktop::sounds::samples;

#[test]
fn every_sound_is_short_quiet_and_free_of_clicks() {
    let all =
        [Cue::ListeningStarted, Cue::ListeningStopped, Cue::Cancelled, Cue::Clicked, Cue::Drawing, Cue::Done, Cue::Attention];
    for cue in all {
        let sound = samples(cue);
        let loudest = sound.iter().fold(0.0f32, |loudest, sample| loudest.max(sample.abs()));
        assert!((0.02..0.2).contains(&loudest), "{cue:?} reaches {loudest}");
        assert!((1_600..=7_680).contains(&sound.len()), "{cue:?} has {} samples", sound.len());
        let (first, last) = (sound[0].abs(), sound[sound.len() - 1].abs());
        assert!(first < 0.001 && last < 0.001, "{cue:?} starts at {first} and ends at {last}");
    }
}
