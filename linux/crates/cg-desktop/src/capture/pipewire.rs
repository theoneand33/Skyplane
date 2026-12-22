use super::{Picture, Pictures, PixelOrder, RawPicture, Screen};
use cg_core::clock::monotonic_ms;
use cg_core::models::Rect2D;
use pipewire::channel;
use pipewire::context::ContextRc;
use pipewire::core::CoreRc;
use pipewire::keys;
use pipewire::main_loop::MainLoopRc;
use pipewire::properties::properties;
use pipewire::spa::buffer::ChunkFlags;
use pipewire::spa::param::ParamType;
use pipewire::spa::param::format::{FormatProperties, MediaSubtype, MediaType};
use pipewire::spa::param::video::{VideoFormat, VideoInfoRaw};
use pipewire::spa::pod::serialize::PodSerializer;
use pipewire::spa::pod::{Pod, Value, object, property};
use pipewire::spa::utils::{Direction, Fraction, Rectangle, SpaTypes};
use pipewire::stream::{StreamBox, StreamFlags, StreamListener, StreamState};
use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::thread::JoinHandle;
use tokio::sync::watch;

/// A screen the user has shared.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SharedScreen {
    /// Its stream in PipeWire.
    pub node: u32,
    /// Global screen points.
    pub bounds: Rect2D,
}

/// Receives the shared screens until dropped.
pub struct PipeWire {
    screens: Vec<(Rect2D, Pictures)>,
    stop: channel::Sender<()>,
    thread: Option<JoinHandle<()>>,
}

type Sender = watch::Sender<Option<Arc<Picture>>>;

/// The most pictures a second that are asked for. A still screen sends none.
pub const PICTURES_PER_SECOND: u32 = 10;

impl PipeWire {
    /// `remote` is the connection the ScreenCast portal gives, which reaches only the shared screens.
    pub fn open(remote: OwnedFd, shared: &[SharedScreen]) -> std::io::Result<Self> {
        let (stop, stopped) = channel::channel();
        let (mut screens, mut senders) = (Vec::new(), Vec::new());
        for screen in shared {
            let (sender, pictures) = watch::channel(None);
            screens.push((screen.bounds, pictures));
            senders.push((screen.node, sender));
        }
        // Whatever ends the thread closes the channels, which tells the capture.
        let run = move || drop(receive(remote, senders, stopped));
        let thread = std::thread::Builder::new().name("screen".into()).spawn(run)?;
        Ok(Self { screens, stop, thread: Some(thread) })
    }
}

impl Screen for PipeWire {
    fn pictures(&self, bounds: Rect2D) -> Option<Pictures> {
        // The portal rounds to whole points.
        let is_near = |shared: &Rect2D| (shared.x - bounds.x).abs() <= 1.0 && (shared.y - bounds.y).abs() <= 1.0;
        self.screens.iter().find(|(shared, _)| is_near(shared)).map(|(_, pictures)| pictures.clone())
    }
}

impl Drop for PipeWire {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn receive(remote: OwnedFd, screens: Vec<(u32, Sender)>, stopped: channel::Receiver<()>) -> Result<(), pipewire::Error> {
    pipewire::init();
    let main_loop = MainLoopRc::new(None)?;
    let context = ContextRc::new(&main_loop, None)?;
    let core = context.connect_fd_rc(remote, None)?;
    let _stopped = stopped.attach(main_loop.loop_(), {
        let main_loop = main_loop.clone();
        move |()| main_loop.quit()
    });
    let server = core.add_listener_local().error({
        let main_loop = main_loop.clone();
        move |id, _, _, _| {
            if id == pipewire::core::PW_ID_CORE {
                main_loop.quit();
            }
        }
    });
    let _server = server.register();
    let streams = screens.into_iter().map(|(node, sender)| follow(&core, &main_loop, node, sender));
    let _streams = streams.collect::<Result<Vec<_>, _>>()?;
    main_loop.run();
    Ok(())
}

/// Receives one screen while the result lives.
fn follow<'a>(
    core: &'a CoreRc,
    main_loop: &MainLoopRc,
    node: u32,
    sender: Sender,
) -> Result<(StreamListener<VideoInfoRaw>, StreamBox<'a>), pipewire::Error> {
    let properties = properties! {
        *keys::MEDIA_TYPE => "Video",
        *keys::MEDIA_CATEGORY => "Capture",
        *keys::MEDIA_ROLE => "Screen",
        *keys::APP_NAME => "Cloudglide",
    };
    let stream = StreamBox::new(core, "Cloudglide screen", properties)?;
    let main_loop = main_loop.clone();
    let listener = stream
        .add_local_listener_with_user_data(VideoInfoRaw::default())
        .state_changed(move |_, _, _, state| {
            // The user stopped sharing, or a screen was unplugged. Capture must start anew.
            if matches!(state, StreamState::Error(_) | StreamState::Unconnected) {
                main_loop.quit();
            }
        })
        .param_changed(|_, format, id, param| {
            if let Some(param) = param.filter(|_| id == ParamType::Format.as_raw()) {
                let _ = format.parse(param);
            }
        })
        .process(move |stream, format| {
            // Only the newest waiting picture is of use.
            let Some(mut buffer) = std::iter::from_fn(|| stream.dequeue_buffer()).last() else { return };
            let Some(data) = buffer.datas_mut().first_mut() else { return };
            let chunk = data.chunk();
            let (offset, stride) = (chunk.offset() as usize, chunk.stride());
            // KWin also sends empty buffers, for example when only the pointer moved.
            if chunk.size() == 0 || chunk.flags().contains(ChunkFlags::CORRUPTED) {
                return;
            }
            let order = match format.format() {
                VideoFormat::RGBx | VideoFormat::RGBA => PixelOrder::Rgbx,
                VideoFormat::BGRx | VideoFormat::BGRA => PixelOrder::Bgrx,
                _ => return,
            };
            let size = format.size();
            let Some(pixels) = data.data().and_then(|bytes| bytes.get(offset..)) else { return };
            let Ok(stride) = usize::try_from(stride) else { return };
            let raw = RawPicture { width: size.width, height: size.height, stride, order, pixels };
            if let Some(picture) = Picture::new(raw, monotonic_ms()) {
                sender.send_replace(Some(Arc::new(picture)));
            }
        })
        .register()?;
    let format = wanted_format();
    let mut formats = [Pod::from_bytes(&format).expect("it was just written")];
    stream.connect(Direction::Input, Some(node), StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS, &mut formats)?;
    Ok((listener, stream))
}

/// Four bytes per pixel in shared memory, at most [`PICTURES_PER_SECOND`]. Naming no modifier rules out
/// GPU buffers, which would need a graphics context to read.
fn wanted_format() -> Vec<u8> {
    let format = object!(
        SpaTypes::ObjectParamFormat,
        ParamType::EnumFormat,
        property!(FormatProperties::MediaType, Id, MediaType::Video),
        property!(FormatProperties::MediaSubtype, Id, MediaSubtype::Raw),
        property!(
            FormatProperties::VideoFormat,
            Choice,
            Enum,
            Id,
            VideoFormat::BGRx,
            VideoFormat::BGRx,
            VideoFormat::RGBx,
            VideoFormat::BGRA,
            VideoFormat::RGBA,
        ),
        property!(
            FormatProperties::VideoSize,
            Choice,
            Range,
            Rectangle,
            Rectangle { width: 1920, height: 1080 },
            Rectangle { width: 1, height: 1 },
            Rectangle { width: 16384, height: 16384 }
        ),
        // Zero stands for a rate that varies with what happens on the screen.
        property!(FormatProperties::VideoFramerate, Fraction, Fraction { num: 0, denom: 1 }),
        property!(
            FormatProperties::VideoMaxFramerate,
            Choice,
            Range,
            Fraction,
            Fraction { num: PICTURES_PER_SECOND, denom: 1 },
            Fraction { num: 1, denom: 1 },
            Fraction { num: PICTURES_PER_SECOND, denom: 1 }
        ),
    );
    let written = PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &Value::Object(format));
    written.expect("a fixed format can be written").0.into_inner()
}
