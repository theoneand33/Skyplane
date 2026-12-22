use super::RATE;
use ::pipewire::context::ContextRc;
use ::pipewire::keys;
use ::pipewire::main_loop::MainLoopRc;
use ::pipewire::properties::properties;
use ::pipewire::spa::param::ParamType;
use ::pipewire::spa::param::audio::{AudioFormat, AudioInfoRaw};
use ::pipewire::spa::pod::serialize::PodSerializer;
use ::pipewire::spa::pod::{Object, Pod, Value};
use ::pipewire::spa::utils::{Direction, SpaTypes};
use ::pipewire::stream::{StreamBox, StreamFlags, StreamState};
use std::time::Duration;

/// Longer than any sound. Without an output device a stream waits for one, and a late sound misleads.
const LIMIT: Duration = Duration::from_secs(1);

pub fn play(samples: Vec<f32>) -> Result<(), ::pipewire::Error> {
    ::pipewire::init();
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
