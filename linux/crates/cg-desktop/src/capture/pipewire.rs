use super::{Picture, Pictures, PixelOrder, RawPicture, Screen};
use crate::windows::Pointer;
use cg_core::clock::monotonic_ms;
use cg_core::models::{Point2D, Rect2D};
use pipewire::channel;
use pipewire::context::ContextRc;
use pipewire::core::CoreRc;
use pipewire::keys;
use pipewire::main_loop::MainLoopRc;
use pipewire::properties::properties;
use pipewire::spa::buffer::ChunkFlags;
use pipewire::spa::buffer::meta::MetaCursor;
use pipewire::spa::param::ParamType;
use pipewire::spa::param::format::{FormatProperties, MediaSubtype, MediaType};
use pipewire::spa::param::video::{VideoFormat, VideoInfoRaw};
use pipewire::spa::pod::serialize::PodSerializer;
use pipewire::spa::pod::{Object, Pod, Property, Value, object, property};
use pipewire::spa::sys;
use pipewire::spa::utils::{Direction, Fraction, Id, Rectangle, SpaTypes};
use pipewire::stream::{StreamBox, StreamFlags, StreamListener, StreamState};
use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;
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
    pointer: Pointer,
    stop: channel::Sender<()>,
    thread: Option<JoinHandle<()>>,
}

/// Where what one screen sends goes.
struct Receiver {
    screen: SharedScreen,
    pictures: watch::Sender<Option<Arc<Picture>>>,
    pointer: watch::Sender<Option<Point2D>>,
}

/// The most pictures a second that are asked for. A still screen sends none.
pub const PICTURES_PER_SECOND: u32 = 30;

impl PipeWire {
    /// `remote` is the connection the ScreenCast portal gives, which reaches only the shared screens.
    pub fn open(remote: OwnedFd, shared: &[SharedScreen]) -> std::io::Result<Self> {
        let (stop, stopped) = channel::channel();
        let (mut screens, mut receivers) = (Vec::new(), Vec::new());
        let pointer = watch::Sender::new(None);
        for screen in shared {
            let (sender, pictures) = watch::channel(None);
            screens.push((screen.bounds, pictures));
            receivers.push(Receiver { screen: *screen, pictures: sender, pointer: pointer.clone() });
        }
        // Whatever ends the thread closes the channels, which tells the capture.
        let run = move || drop(receive(remote, receivers, stopped));
        let pointer = pointer.subscribe();
        let thread = std::thread::Builder::new().name("screen".into()).spawn(run)?;
        Ok(Self { screens, pointer, stop, thread: Some(thread) })
    }

    /// Returns whether a picture of every screen is there, or comes within `limit`.
    pub async fn has_pictures(&self, limit: Duration) -> bool {
        let first = self.screens.iter().map(async |(_, pictures)| pictures.clone().wait_for(Option::is_some).await.is_ok());
        let all = futures_util::future::join_all(first);
        tokio::time::timeout(limit, all).await.is_ok_and(|have| have.into_iter().all(|has| has))
    }

    /// Where the pointer is, if the portal was asked to send that beside the pictures.
    pub fn pointer(&self) -> Pointer {
        self.pointer.clone()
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

fn receive(remote: OwnedFd, screens: Vec<Receiver>, stopped: channel::Receiver<()>) -> Result<(), pipewire::Error> {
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
    let streams = screens.into_iter().map(|receiver| follow(&core, &main_loop, receiver));
    let _streams = streams.collect::<Result<Vec<_>, _>>()?;
    main_loop.run();
    Ok(())
}

/// Receives one screen while the result lives.
fn follow<'a>(
    core: &'a CoreRc,
    main_loop: &MainLoopRc,
    receiver: Receiver,
) -> Result<(StreamListener<VideoInfoRaw>, StreamBox<'a>), pipewire::Error> {
    let node = receiver.screen.node;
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
        .param_changed(|stream, format, id, param| {
            if let Some(param) = param.filter(|_| id == ParamType::Format.as_raw()) {
                let _ = format.parse(param);
                let wanted = wanted_pointer();
                // Without it there is only no place of the pointer.
                let _ = stream.update_params(&mut [Pod::from_bytes(&wanted).expect("it was just written")]);
            }
        })
        .process(move |stream, format| {
            // Only the newest waiting picture is of use.
            let Some(mut buffer) = std::iter::from_fn(|| stream.dequeue_buffer()).last() else { return };
            let size = format.size();
            if let Some(cursor) = buffer.find_meta::<MetaCursor>().filter(|cursor| cursor.is_valid()) {
                let (at, bounds) = (cursor.position(), receiver.screen.bounds);
                let place =
                    |at: i32, pixels: u32, from: f64, points: f64| from + f64::from(at) * points / f64::from(pixels.max(1));
                let x = place(at.x, size.width, bounds.x, bounds.width);
                let y = place(at.y, size.height, bounds.y, bounds.height);
                receiver.pointer.send_replace(Some(Point2D::new(x, y)));
            }
            let Some(data) = buffer.datas_mut().first_mut() else { return };
            let chunk = data.chunk();
            let (offset, stride) = (chunk.offset() as usize, chunk.stride());
            // Desktops also send empty buffers, for example when only the pointer moved.
            if chunk.size() == 0 || chunk.flags().contains(ChunkFlags::CORRUPTED) {
                return;
            }
            let order = match format.format() {
                VideoFormat::RGBx | VideoFormat::RGBA => PixelOrder::Rgbx,
                VideoFormat::BGRx | VideoFormat::BGRA => PixelOrder::Bgrx,
                _ => return,
            };
            let Some(pixels) = data.data().and_then(|bytes| bytes.get(offset..)) else { return };
            let Ok(stride) = usize::try_from(stride) else { return };
            let raw = RawPicture { width: size.width, height: size.height, stride, order, pixels };
            if let Some(picture) = Picture::new(raw, monotonic_ms()) {
                receiver.pictures.send_replace(Some(Arc::new(picture)));
            }
        })
        .register()?;
    let format = write(wanted_format());
    let mut formats = [Pod::from_bytes(&format).expect("it was just written")];
    stream.connect(Direction::Input, Some(node), StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS, &mut formats)?;
    Ok((listener, stream))
}

/// Four bytes per pixel in shared memory, at most [`PICTURES_PER_SECOND`]. Naming no modifier rules out
/// GPU buffers, which would need a graphics context to read.
fn wanted_format() -> Object {
    object!(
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
        // Zero stands for a rate that varies with what happens on the screen. COSMIC has only a fixed one.
        property!(
            FormatProperties::VideoFramerate,
            Choice,
            Range,
            Fraction,
            Fraction { num: 0, denom: 1 },
            Fraction { num: 0, denom: 1 },
            Fraction { num: 1000, denom: 1 }
        ),
        property!(
            FormatProperties::VideoMaxFramerate,
            Choice,
            Range,
            Fraction,
            Fraction { num: PICTURES_PER_SECOND, denom: 1 },
            Fraction { num: 1, denom: 1 },
            Fraction { num: PICTURES_PER_SECOND, denom: 1 }
        ),
    )
}

/// The pointer's place beside each picture. Its image would follow it, which is of no use here.
fn wanted_pointer() -> Vec<u8> {
    let size = size_of::<sys::spa_meta_cursor>() as i32;
    write(Object {
        type_: SpaTypes::ObjectParamMeta.as_raw(),
        id: ParamType::Meta.as_raw(),
        properties: vec![
            Property::new(sys::SPA_PARAM_META_type, Value::Id(Id(sys::SPA_META_Cursor))),
            Property::new(sys::SPA_PARAM_META_size, Value::Int(size)),
        ],
    })
}

fn write(object: Object) -> Vec<u8> {
    let written = PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &Value::Object(object));
    written.expect("a fixed object can be written").0.into_inner()
}
