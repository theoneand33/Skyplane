//! The microphone, through PipeWire. PipeWire converts to 16 kHz mono and moves the stream when the
//! user plugs in or picks another device.

mod listener;

pub use listener::Listener;

use cg_core::clock::monotonic_ms;
use cg_core::ports::VoiceEvent;
use cg_core::vad::SAMPLE_RATE;
use pipewire::channel;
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
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::thread::JoinHandle;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

/// PipeWire starts sending sound well within this when there is a microphone.
const START_LIMIT: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("Microphone unavailable. Check your audio input.")]
pub struct Unavailable;

/// Listens until dropped.
pub struct Microphone {
    orders: channel::Sender<Order>,
    thread: Option<JoinHandle<()>>,
}

enum Order {
    AssistantBusy(bool),
    /// Answers whether something was being said.
    Finish(oneshot::Sender<bool>),
    Stop,
}

impl Microphone {
    /// Starts listening. What is heard goes to `events`.
    pub async fn open(events: mpsc::UnboundedSender<VoiceEvent>) -> Result<Self, Unavailable> {
        let (orders, inbox) = channel::channel();
        let (started, start) = oneshot::channel();
        let thread = std::thread::Builder::new()
            .name("microphone".into())
            .spawn(move || {
                // Without a connection `started` is dropped, which reports the failure.
                let _ = listen(inbox, &events, started);
            })
            .map_err(|_| Unavailable)?;
        let microphone = Self { orders, thread: Some(thread) };
        match tokio::time::timeout(START_LIMIT, start).await {
            Ok(Ok(())) => Ok(microphone),
            _ => Err(Unavailable),
        }
    }

    /// While the assistant is busy only clear speech counts, so noise does not interrupt it.
    pub fn set_assistant_busy(&self, busy: bool) {
        let _ = self.orders.send(Order::AssistantBusy(busy));
    }

    /// Ends the current utterance without waiting for silence. False if nothing was being said.
    pub async fn finish(&self) -> bool {
        let (answer, answered) = oneshot::channel();
        self.orders.send(Order::Finish(answer)).is_ok() && answered.await.unwrap_or(false)
    }
}

impl Drop for Microphone {
    fn drop(&mut self) {
        let _ = self.orders.send(Order::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn listen(
    inbox: channel::Receiver<Order>,
    events: &mpsc::UnboundedSender<VoiceEvent>,
    started: oneshot::Sender<()>,
) -> Result<(), pipewire::Error> {
    pipewire::init();
    let main_loop = MainLoopRc::new(None)?;
    let context = ContextRc::new(&main_loop, None)?;
    let core = context.connect_rc(None)?;
    let listener = Rc::new(RefCell::new(Listener::default()));
    let lost = Rc::new(Cell::new(false));

    let _orders = inbox.attach(main_loop.loop_(), {
        let (listener, main_loop, events) = (listener.clone(), main_loop.clone(), events.clone());
        move |order| match order {
            Order::AssistantBusy(busy) => listener.borrow_mut().set_assistant_busy(busy),
            Order::Finish(answer) => {
                let last = listener.borrow_mut().finish();
                let _ = answer.send(last.is_some());
                last.map(|event| events.send(event));
            }
            Order::Stop => main_loop.quit(),
        }
    });

    let _server = core.add_listener_local().error({
        let (main_loop, lost) = (main_loop.clone(), lost.clone());
        move |id, _, _, _| {
            if id == pipewire::core::PW_ID_CORE {
                lost.set(true);
                main_loop.quit();
            }
        }
    });
    let _server = _server.register();

    let properties = properties! {
        *keys::MEDIA_TYPE => "Audio",
        *keys::MEDIA_CATEGORY => "Capture",
        *keys::MEDIA_ROLE => "Communication",
        *keys::APP_NAME => "Cloudglide",
    };
    let stream = StreamBox::new(&core, "Cloudglide voice", properties)?;
    let started = Cell::new(Some(started));
    // Without RT_PROCESS both callbacks run on this thread, so they may allocate and lock.
    let _stream = stream
        .add_local_listener::<()>()
        .state_changed({
            let (main_loop, lost) = (main_loop.clone(), lost.clone());
            move |_, (), _, state| match state {
                StreamState::Streaming => {
                    started.take().map(|started| started.send(()));
                }
                StreamState::Error(_) => {
                    lost.set(true);
                    main_loop.quit();
                }
                _ => {}
            }
        })
        .process({
            let events = events.clone();
            move |stream, ()| {
                let Some(mut buffer) = stream.dequeue_buffer() else { return };
                let Some(data) = buffer.datas_mut().first_mut() else { return };
                let (offset, size) = (data.chunk().offset() as usize, data.chunk().size() as usize);
                let Some(bytes) = data.data().and_then(|bytes| bytes.get(offset..offset + size)) else { return };
                let samples: Vec<f32> = bytes.as_chunks().0.iter().copied().map(f32::from_le_bytes).collect();
                listener.borrow_mut().hear(&samples, monotonic_ms(), &mut |event| {
                    let _ = events.send(event);
                });
            }
        })
        .register()?;

    let mut audio = AudioInfoRaw::new();
    audio.set_format(AudioFormat::F32LE);
    audio.set_rate(SAMPLE_RATE);
    audio.set_channels(1);
    let format = Value::Object(Object {
        type_: SpaTypes::ObjectParamFormat.as_raw(),
        id: ParamType::EnumFormat.as_raw(),
        properties: audio.into(),
    });
    let format = PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &format).map(|(written, _)| written.into_inner());
    let format = format.expect("a fixed format can be written");
    let mut formats = [Pod::from_bytes(&format).expect("it was just written")];
    stream.connect(Direction::Input, None, StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS, &mut formats)?;

    main_loop.run();
    if lost.get() {
        let _ = events.send(VoiceEvent::Lost);
    }
    Ok(())
}
