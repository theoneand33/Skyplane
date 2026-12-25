use super::{Given, Input, InputError, Keymap, SpareKeys, TextUse};
use crate::wayland::{Outputs, dispatch, follow_outputs, offers};
use crate::windows::{Pointer, PointerPosition, bounds_of};
use cg_core::clock::monotonic_ms;
use cg_core::key_chord::KeyChord;
use cg_core::models::{Point2D, Rect2D};
use std::io::Write;
use std::os::fd::AsFd;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tokio::sync::watch;
use tokio::task::JoinHandle;
use wayland_client::globals::registry_queue_init;
use wayland_client::protocol::wl_keyboard::{self, KeymapFormat, WlKeyboard};
use wayland_client::protocol::wl_pointer::{Axis, AxisSource, ButtonState};
use wayland_client::protocol::wl_seat::{self, Capability, WlSeat};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, WEnum, delegate_noop};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1 as Keyboards;
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1 as Keyboard;
use wayland_protocols_wlr::virtual_pointer::v1::client::zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1 as Pointers;
use wayland_protocols_wlr::virtual_pointer::v1::client::zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1 as VirtualPointer;

/// Places are whole numbers for the compositor, so they are sent in this fraction of a point.
const PER_POINT: f64 = 256.0;
/// How far a view goes for one unit of a scroll. The protocol means points, but applications take ten units for one step
/// of a wheel, whatever the source: Chromium goes 12 points for each, GTK 3 about 10 and GTK 4 only 2.5. This is the
/// most of them, so that no view goes too far. The engine adds what is missing. A zoom has no distance on the screen, so
/// its units are sent as they are.
const POINTS_PER_UNIT: f64 = 12.0;

/// Input through a pointer and a keyboard that Skyplane adds to the desktop. wlroots, niri and
/// Hyprland let any program do that.
pub struct VirtualInput {
    connection: Connection,
    pointer: VirtualPointer,
    shared: Arc<Mutex<Shared>>,
    /// Where the pointer was sent last.
    sent: watch::Sender<Option<PointerPosition>>,
    follower: JoinHandle<()>,
}

struct Shared {
    keyboards: KeyboardMaker,
    /// The one that types now.
    keyboard: Keyboard,
    keymap: Keymap,
    spare: SpareKeys,
    /// Around all screens.
    bounds: Rect2D,
    held: Vec<u32>,
}

impl Shared {
    /// The modifiers, as XKB's mask, of all keys that are held.
    fn modifiers(&self) -> u32 {
        self.held.iter().fold(0, |all, key| all | self.keymap.modifier(*key))
    }
}

/// Adds keyboards to the desktop.
struct KeyboardMaker {
    keyboards: Keyboards,
    seat: WlSeat,
    queue: QueueHandle<Follower>,
}

impl KeyboardMaker {
    fn make(&self) -> Keyboard {
        self.keyboards.create_virtual_keyboard(&self.seat, &self.queue, ())
    }
}

struct Follower {
    outputs: Outputs,
    shared: Arc<Mutex<Shared>>,
    /// The user's layout, which the virtual keyboard has too, apart from its spare keys.
    text: String,
    real_keyboard: Option<WlKeyboard>,
}

impl VirtualInput {
    /// `None` if the compositor does not offer that.
    pub fn connect() -> Result<Option<Self>, InputError> {
        Self::on(Connection::connect_to_env().map_err(failed)?)
    }

    /// The same for the compositor behind `connection`.
    pub fn on(connection: Connection) -> Result<Option<Self>, InputError> {
        let (globals, mut queue) = registry_queue_init::<Follower>(&connection).map_err(failed)?;
        if [Pointers::interface().name, Keyboards::interface().name].iter().any(|name| !offers(&globals, name)) {
            return Ok(None);
        }
        let to_us = queue.handle();
        let seat: WlSeat = globals.bind(&to_us, 1..=1, ()).map_err(failed)?;
        let pointers: Pointers = globals.bind(&to_us, 1..=2, ()).map_err(failed)?;
        let keyboards: Keyboards = globals.bind(&to_us, 1..=1, ()).map_err(failed)?;
        let pointer = pointers.create_virtual_pointer(Some(&seat), &to_us, ());
        let keyboards = KeyboardMaker { keyboards, seat, queue: to_us.clone() };
        let shared = Arc::new(Mutex::new(Shared {
            keyboard: keyboards.make(),
            keyboards,
            keymap: Keymap::default(),
            spare: SpareKeys::default(),
            bounds: Rect2D::default(),
            held: Vec::new(),
        }));
        let mut follower = Follower {
            outputs: Outputs::bind(&globals, &to_us),
            shared: shared.clone(),
            text: String::new(),
            real_keyboard: None,
        };
        // The compositor names the devices, then sends the layout, and then has read ours.
        for _ in 0..2 {
            queue.roundtrip(&mut follower).map_err(failed)?;
        }
        if follower.text.is_empty() {
            // No keyboard is plugged in. The defaults of XKB come from the environment.
            follower.use_layout(Keymap::default_text().ok_or_else(|| failed("there is no keyboard layout"))?)?;
        }
        queue.roundtrip(&mut follower).map_err(failed)?;
        let events = dispatch(connection.clone(), queue, follower);
        let follower = tokio::spawn(async move { drop(events.await) });
        Ok(Some(Self { connection, pointer, shared, sent: watch::Sender::new(None), follower }))
    }

    /// Where Skyplane last put the pointer, for desktops that do not tell where it is.
    pub fn pointer(&self) -> Pointer {
        self.sent.subscribe()
    }

    fn shared(&self) -> MutexGuard<'_, Shared> {
        lock(&self.shared)
    }

    fn flush(&self) -> Result<(), InputError> {
        self.connection.flush().map_err(|error| InputError(format!("The input was not sent: {error}")))
    }
}

impl Input for VirtualInput {
    fn move_to(&self, to: Point2D) -> Result<(), InputError> {
        let bounds = self.shared().bounds;
        let whole = |value: f64| (value.max(0.0) * PER_POINT).round() as u32;
        let (x, y) = (whole((to.x - bounds.x).min(bounds.width)), whole((to.y - bounds.y).min(bounds.height)));
        self.pointer.motion_absolute(now(), x, y, whole(bounds.width), whole(bounds.height));
        self.pointer.frame();
        self.flush()?;
        self.sent.send_replace(Some(to.into()));
        Ok(())
    }

    fn button(&self, button: u32, pressed: bool) -> Result<(), InputError> {
        self.pointer.button(now(), button, if pressed { ButtonState::Pressed } else { ButtonState::Released });
        self.pointer.frame();
        self.flush()
    }

    fn scroll(&self, x: f64, y: f64) -> Result<(), InputError> {
        let is_zoom = self.shared().modifiers() != 0;
        let points = if is_zoom { 1.0 } else { POINTS_PER_UNIT };
        self.pointer.axis_source(AxisSource::Continuous);
        for (axis, amount) in [(Axis::VerticalScroll, y), (Axis::HorizontalScroll, x)] {
            if amount != 0.0 {
                self.pointer.axis(now(), axis, amount / points);
            }
        }
        self.pointer.frame();
        self.flush()
    }

    fn scrolls_short(&self) -> bool {
        true
    }

    fn key(&self, key: u32, pressed: bool) -> Result<(), InputError> {
        let mut shared = self.shared();
        shared.held.retain(|held| *held != key);
        if pressed {
            shared.held.push(key);
        }
        shared.keyboard.key(now(), key, pressed.into());
        // The compositor does not work out what a modifier key of this keyboard does.
        if shared.keymap.modifier(key) != 0 {
            shared.keyboard.modifiers(shared.modifiers(), 0, 0, 0);
        }
        drop(shared);
        self.flush()
    }

    fn keys(&self, chord: &KeyChord) -> Option<Vec<u32>> {
        // This keyboard always uses the first layout, whichever one the user's own is set to.
        self.shared().keymap.keys(chord, 0)
    }

    fn text_use(&self, c: char) -> TextUse {
        if self.shared().spare.can_give(c) { TextUse::MissingKeys } else { TextUse::Never }
    }

    /// There is no text on this keyboard, so its spare keys get the characters.
    fn text(&self, text: &str) -> Result<(), InputError> {
        // Held until the end, so that the user's layout does not change in between.
        let mut shared = self.shared();
        for c in text.chars() {
            let given = shared.spare.give(c);
            let Given { key, layout } = given.ok_or_else(|| InputError(format!("No key can type \"{c}\".")))?;
            // Hyprland tells an input method, such as Fcitx, the layout of a keyboard only when another
            // keyboard is used. It would go on with the old layout, and lose the character or take it for
            // another one. So each layout gets a keyboard of its own.
            let before = match layout {
                Some(layout) => {
                    let keyboard = shared.keyboards.make();
                    if let Err(error) = send_layout(&keyboard, &layout, shared.modifiers()) {
                        keyboard.destroy();
                        // The compositor has none of what is on the spare keys by now.
                        shared.spare = SpareKeys::new(shared.spare.layout().to_owned());
                        return Err(error);
                    }
                    Some(std::mem::replace(&mut shared.keyboard, keyboard))
                }
                None => None,
            };
            for pressed in [true, false] {
                shared.keyboard.key(now(), key, pressed.into());
            }
            // Only now, so that the desktop is never without a keyboard.
            if let Some(before) = before {
                before.destroy();
            }
        }
        self.flush()
    }
}

impl Drop for VirtualInput {
    fn drop(&mut self) {
        self.follower.abort();
        let shared = self.shared();
        if shared.spare.are_used() {
            // The compositor may go on with the last layout until the user presses a key.
            let _ = send_layout(&shared.keyboard, shared.spare.layout(), 0);
        }
        shared.keyboard.destroy();
        drop(shared);
        self.pointer.destroy();
        let _ = self.connection.flush();
    }
}

impl Follower {
    fn measure(&mut self, _: &QueueHandle<Self>) {
        lock(&self.shared).bounds = bounds_of(&self.outputs.screens());
    }

    /// Gives the virtual keyboard the layout of the real one, so that a change between the two
    /// changes nothing for applications.
    fn use_layout(&mut self, text: String) -> Result<(), InputError> {
        // The compositor sends back what it got from here.
        if text == self.text || SpareKeys::is_own(&text) {
            return Ok(());
        }
        let Some(keymap) = Keymap::parse(text.clone()) else { return Ok(()) };
        let mut shared = lock(&self.shared);
        send_layout(&shared.keyboard, &text, 0)?;
        (shared.keymap, shared.held, shared.spare) = (keymap, Vec::new(), SpareKeys::new(text.clone()));
        self.text = text;
        Ok(())
    }
}

follow_outputs!(Follower, Follower::measure);
delegate_noop!(Follower: Pointers);
delegate_noop!(Follower: Keyboards);
delegate_noop!(Follower: VirtualPointer);
delegate_noop!(Follower: Keyboard);

impl Dispatch<WlSeat, ()> for Follower {
    fn event(state: &mut Self, seat: &WlSeat, event: wl_seat::Event, _: &(), _: &Connection, queue: &QueueHandle<Self>) {
        if let wl_seat::Event::Capabilities { capabilities: WEnum::Value(has) } = event
            && has.contains(Capability::Keyboard)
            && state.real_keyboard.is_none()
        {
            state.real_keyboard = Some(seat.get_keyboard(queue, ()));
        }
    }
}

impl Dispatch<WlKeyboard, ()> for Follower {
    fn event(state: &mut Self, _: &WlKeyboard, event: wl_keyboard::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_keyboard::Event::Keymap { format: WEnum::Value(KeymapFormat::XkbV1), fd, size } = event
            && let Some(text) = Keymap::read_text(&fd, size)
        {
            // Without it the last layout stays, which is right for all users with one.
            let _ = state.use_layout(text);
        }
    }
}

/// Gives the keyboard a layout, and the modifiers that are held on it.
fn send_layout(keyboard: &Keyboard, text: &str, modifiers: u32) -> Result<(), InputError> {
    let unsent = |error: &dyn std::fmt::Display| InputError(format!("The keyboard layout was not sent: {error}"));
    let mut file = tempfile::tempfile().map_err(|error| unsent(&error))?;
    file.write_all(text.as_bytes()).and_then(|()| file.write_all(&[0])).map_err(|error| unsent(&error))?;
    let size = u32::try_from(text.len() + 1).map_err(|error| unsent(&error))?;
    keyboard.keymap(KeymapFormat::XkbV1.into(), file.as_fd(), size);
    keyboard.modifiers(modifiers, 0, 0, 0);
    Ok(())
}

fn now() -> u32 {
    // It is meant to start over after some weeks.
    monotonic_ms() as u64 as u32
}

fn failed(error: impl std::fmt::Display) -> InputError {
    InputError(format!("Input control could not start: {error}"))
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}
