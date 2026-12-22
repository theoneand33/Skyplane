//! Short sounds that say what Cloudglide does. PipeWire plays them on the user's default device.

use cg_core::assistant::Cue;
use pipewire::context::ContextRc;
use pipewire::keys;
use pipewire::main_loop::MainLoopRc;
use pipewire::properties::properties;
use pipewire::spa::param::ParamType;
use pipewire::spa::param::audio::{AudioFormat, AudioInfoRaw};
use pipewire::spa::pod::serialize::PodSerializer;
use pipewire::spa::pod::{Object, Pod, Value};
use pipewire::spa::utils::{Direction, SpaTypes};
use pipewire::stream::{StreamBox, StreamFlags, StreamState};
use std::f64::consts::PI;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

const RATE: u32 = 48_000;
/// Longer than any sound. Without an output device a stream waits for one, and a late sound misleads.
const LIMIT: Duration = Duration::from_secs(1);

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

fn play(samples: Vec<f32>) -> Result<(), pipewire::Error> {
    pipewire::init();
    let main_loop = MainLoopRc::new(None)?;
    let context = ContextRc::new(&main_loop, None)?;
    let core = context.connect_rc(None)?;
    let properties = properties! {
        *keys::MEDIA_TYPE => "Audio",
        *keys::MEDIA_CATEGORY => "Playback",
        *keys::MEDIA_ROLE => "Notification",
        *keys::APP_NAME => "Cloudglide",
    };
    let stream = StreamBox::new(&core, "Cloudglide sound", properties)?;
    let mut left: Vec<u8> = samples.into_iter().flat_map(f32::to_le_bytes).collect();
    // Without RT_PROCESS the callbacks run on this thread, so they may allocate.
    let _stream = stream
        .add_local_listener::<()>()
        .state_changed({
            let main_loop = main_loop.clone();
            move |_, (), _, state| {
                if matches!(state, StreamState::Error(_)) {
                    main_loop.quit();
                }
            }
        })
        .process(move |stream, ()| {
            if left.is_empty() {
                let _ = stream.flush(true);
                return;
            }
            let Some(mut buffer) = stream.dequeue_buffer() else { return };
            let Some(data) = buffer.datas_mut().first_mut() else { return };
            let Some(bytes) = data.data() else { return };
            let count = (bytes.len() - bytes.len() % size_of::<f32>()).min(left.len());
            bytes[..count].copy_from_slice(&left[..count]);
            left.drain(..count);
            let chunk = data.chunk_mut();
            *chunk.offset_mut() = 0;
            *chunk.stride_mut() = size_of::<f32>() as i32;
            *chunk.size_mut() = count as u32;
        })
        .drained({
            let main_loop = main_loop.clone();
            move |_, ()| main_loop.quit()
        })
        .register()?;

    let limit = main_loop.loop_().add_timer({
        let main_loop = main_loop.clone();
        move |_| main_loop.quit()
    });
    limit.update_timer(Some(LIMIT), None).into_result()?;

    let mut audio = AudioInfoRaw::new();
    audio.set_format(AudioFormat::F32LE);
    audio.set_rate(RATE);
    audio.set_channels(1);
    let format = Value::Object(Object {
        type_: SpaTypes::ObjectParamFormat.as_raw(),
        id: ParamType::EnumFormat.as_raw(),
        properties: audio.into(),
    });
    let format = PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &format).map(|(written, _)| written.into_inner());
    let format = format.expect("a fixed format can be written");
    let mut formats = [Pod::from_bytes(&format).expect("it was just written")];
    stream.connect(Direction::Output, None, StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS, &mut formats)?;
    main_loop.run();
    Ok(())
}
