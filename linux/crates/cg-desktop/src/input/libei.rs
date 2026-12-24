use super::{Input, InputError, Keymap, TextUse};
use cg_core::clock::monotonic_ms;
use cg_core::key_chord::KeyChord;
use cg_core::models::Point2D;
use futures_util::StreamExt;
use reis::ei::{self, button::ButtonState, handshake::ContextType, keyboard::KeyState};
use reis::event::{Connection, Device, DeviceCapability, EiEvent};
use reis::tokio::EiConvertEventStream;
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::sync::oneshot;

const START_LIMIT: Duration = Duration::from_secs(5);

/// Input through libei, on the connection the RemoteDesktop portal gives after the user agrees.
pub struct Libei(Arc<Shared>);

struct Shared {
    connection: Connection,
    keys_first: bool,
    state: Mutex<State>,
}

/// The devices the compositor offers. It can pause, replace and remove them at any time.
#[derive(Default)]
struct State {
    /// Only those that accept events now.
    devices: Vec<Device>,
    keymap: Keymap,
    group: u32,
    sequence: u32,
}

impl Libei {
    /// Returns when a pointer and a keyboard are ready. With `keys_first` text is only for what the
    /// keyboard layout lacks.
    pub async fn connect(socket: UnixStream, keys_first: bool) -> Result<Self, InputError> {
        let failed = |error: &dyn std::fmt::Display| InputError(format!("Input control could not start: {error}"));
        let (ready, is_ready) = oneshot::channel();
        // The event stream holds callbacks that must stay on one thread.
        std::thread::Builder::new()
            .name("input events".into())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                    Ok(runtime) => runtime,
                    Err(error) => return drop(ready.send(Err(error.to_string()))),
                };
                runtime.block_on(async {
                    let started = async {
                        socket.set_nonblocking(true).map_err(|error| error.to_string())?;
                        let context = ei::Context::new(socket).map_err(|error| error.to_string())?;
                        context.handshake_tokio("Skyplane", ContextType::Sender).await.map_err(|error| error.to_string())
                    };
                    match started.await {
                        Ok((connection, events)) => {
                            let shared = Arc::new(Shared { connection, keys_first, state: Mutex::default() });
                            shared.follow(events, ready).await;
                        }
                        Err(error) => drop(ready.send(Err(error))),
                    }
                });
            })
            .map_err(|error| failed(&error))?;
        match tokio::time::timeout(START_LIMIT, is_ready).await {
            Ok(Ok(Ok(shared))) => Ok(Self(shared)),
            Ok(Ok(Err(error))) => Err(failed(&error)),
            _ => Err(failed(&"the desktop offered no pointer and keyboard")),
        }
    }
}

impl Drop for Libei {
    fn drop(&mut self) {
        self.0.connection.connection().disconnect();
        let _ = self.0.connection.flush();
    }
}

type Ready = oneshot::Sender<Result<Arc<Shared>, String>>;

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Keeps the devices up to date until the connection ends.
    async fn follow(self: Arc<Self>, mut events: EiConvertEventStream, ready: Ready) {
        let mut ready = Some(ready);
        while let Some(Ok(event)) = events.next().await {
            match event {
                EiEvent::SeatAdded(added) => {
                    use DeviceCapability::{Button, Keyboard, PointerAbsolute, Scroll, Text};
                    added.seat.bind_capabilities(PointerAbsolute | Button | Scroll | Keyboard | Text);
                }
                EiEvent::DeviceAdded(added) => {
                    if let Some(keymap) =
                        added.device.keymap().and_then(|sent| Keymap::parse(Keymap::read_text(&sent.fd, sent.size)?))
                    {
                        self.state().keymap = keymap;
                    }
                    // From version 3 of the protocol a device starts only after this answer.
                    if added.device.device().version() >= 3 {
                        added.device.device().ready();
                    }
                }
                EiEvent::DeviceResumed(resumed) => {
                    let mut state = self.state();
                    state.sequence += 1;
                    resumed.device.device().start_emulating(resumed.serial, state.sequence);
                    state.devices.push(resumed.device);
                }
                EiEvent::DevicePaused(paused) => self.state().devices.retain(|device| *device != paused.device),
                EiEvent::DeviceRemoved(removed) => self.state().devices.retain(|device| *device != removed.device),
                EiEvent::KeyboardModifiers(modifiers) => self.state().group = modifiers.group,
                EiEvent::Disconnected(_) => break,
                _ => {}
            }
            let _ = self.connection.flush();
            let has_all = {
                let state = self.state();
                state.device::<ei::PointerAbsolute>().is_some() && state.device::<ei::Keyboard>().is_some()
            };
            if has_all && let Some(ready) = ready.take() {
                let _ = ready.send(Ok(self.clone()));
            }
        }
        self.state().devices.clear();
    }

    /// Sends one event through the device that has the interface `T`.
    fn send<T: ei::Interface>(&self, event: impl FnOnce(&T, &Device)) -> Result<(), InputError> {
        let state = self.state();
        let (interface, device) =
            state.device::<T>().ok_or_else(|| InputError("The desktop has stopped input control.".into()))?;
        event(&interface, device);
        device.device().frame(self.connection.serial(), (monotonic_ms() * 1000.0) as u64);
        self.connection.flush().map_err(|error| InputError(format!("The input was not sent: {error}")))
    }
}

impl State {
    fn device<T: ei::Interface>(&self) -> Option<(T, &Device)> {
        self.devices.iter().find_map(|device| Some((device.interface::<T>()?, device)))
    }
}

impl Input for Libei {
    fn move_to(&self, to: Point2D) -> Result<(), InputError> {
        self.0.send(|pointer: &ei::PointerAbsolute, _| pointer.motion_absolute(to.x as f32, to.y as f32))
    }

    fn button(&self, button: u32, pressed: bool) -> Result<(), InputError> {
        let state = if pressed { ButtonState::Press } else { ButtonState::Released };
        self.0.send(|buttons: &ei::Button, _| buttons.button(button, state))
    }

    fn scroll(&self, x: f64, y: f64) -> Result<(), InputError> {
        self.0.send(|wheel: &ei::Scroll, _| wheel.scroll(x as f32, y as f32))
    }

    fn key(&self, key: u32, pressed: bool) -> Result<(), InputError> {
        let state = if pressed { KeyState::Press } else { KeyState::Released };
        self.0.send(|keyboard: &ei::Keyboard, _| keyboard.key(key, state))
    }

    fn keys(&self, chord: &KeyChord) -> Option<Vec<u32>> {
        let state = self.0.state();
        state.keymap.keys(chord, state.group)
    }

    fn text_use(&self, _: char) -> TextUse {
        match self.0.state().device::<ei::Text>() {
            None => TextUse::Never,
            Some(_) if self.0.keys_first => TextUse::MissingKeys,
            Some(_) => TextUse::Always,
        }
    }

    fn text(&self, text: &str) -> Result<(), InputError> {
        self.0.send(|keyboard: &ei::Text, _| keyboard.utf8(text))
    }
}
