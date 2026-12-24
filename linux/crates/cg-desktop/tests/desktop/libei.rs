//! The input client against a small compositor that speaks the real protocol.

use cg_core::key_chord::KeyChord;
use cg_core::models::Point2D;
use cg_desktop::input::{Input, LEFT_BUTTON, Libei, TextUse};
use reis::PendingRequestResult;
use reis::eis::{self, button::ButtonState, device::DeviceType, keyboard::KeyState, keyboard::KeymapType};
use reis::handshake::EisHandshaker;
use reis::request::{Connection, Device, DeviceCapability, EisRequest, EisRequestConverter};
use std::io::Write;
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::Duration;
use xkbcommon::xkb;

#[derive(Debug, PartialEq)]
enum Got {
    Pointer(f32, f32),
    Button(u32, bool),
    Scroll(f32, f32),
    Key(u32, bool),
    Text(String),
}

/// What the compositor does when the test says so.
enum Order {
    Pause,
    Resume,
}

struct Compositor {
    input: Receiver<Got>,
    orders: Sender<Order>,
}

impl Compositor {
    fn next(&self) -> Got {
        self.input.recv_timeout(Duration::from_secs(5)).expect("input")
    }
}

/// `offers` are the devices, each with its abilities.
fn compositor(offers: Vec<Vec<DeviceCapability>>) -> (Compositor, UnixStream) {
    let (server, client) = UnixStream::pair().unwrap();
    let ((got, input), (orders, inbox)) = (channel(), channel());
    std::thread::spawn(move || serve(server, &offers, &got, &inbox));
    (Compositor { input, orders }, client)
}

fn serve(socket: UnixStream, offers: &[Vec<DeviceCapability>], got: &Sender<Got>, orders: &Receiver<Order>) {
    socket.set_nonblocking(true).unwrap();
    let context = eis::Context::new(socket).unwrap();
    let mut handshaker = EisHandshaker::new(&context, 1);
    let mut connected: Option<EisRequestConverter> = None;
    let mut devices: Vec<Device> = Vec::new();
    loop {
        match orders.try_recv() {
            Ok(Order::Pause) => devices.iter().for_each(Device::paused),
            Ok(Order::Resume) => devices.iter().for_each(Device::resumed),
            Err(TryRecvError::Empty) => {}
            // The test is over.
            Err(TryRecvError::Disconnected) => return,
        }
        let _ = context.read();
        while let Some(PendingRequestResult::Request(request)) = context.pending_request() {
            let Some(converter) = &mut connected else {
                if let Some(response) = handshaker.handle_request(request).unwrap() {
                    let converter = EisRequestConverter::new(&context, response, 1);
                    let all = offers.iter().flatten().copied().fold(Default::default(), |all, one| all | one);
                    let _ = converter.handle().add_seat(Some("seat"), all);
                    connected = Some(converter);
                }
                continue;
            };
            converter.handle_request(request).unwrap();
            while let Some(request) = converter.next_request() {
                match request {
                    EisRequest::Bind(bind) => {
                        for offer in offers {
                            let abilities = offer.iter().copied().fold(Default::default(), |all, one| all | one);
                            let device = bind.seat.add_device(Some("device"), DeviceType::Virtual, abilities, send_keymap);
                            devices.push(device);
                        }
                    }
                    // Without this answer a compositor may leave the device off for good.
                    EisRequest::Ready(ready) => ready.device.resumed(),
                    request => drop(note(request).map(|input| got.send(input))),
                }
            }
        }
        if let Some(converter) = &connected {
            let connection: &Connection = converter.handle();
            let _ = connection.flush();
        }
        let _ = context.flush();
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn send_keymap(device: &Device) {
    let Some(keyboard) = device.interface::<eis::Keyboard>() else { return };
    let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    let map = xkb::Keymap::new_from_names(&context, "evdev", "pc105", "us", "", None, xkb::KEYMAP_COMPILE_NO_FLAGS).unwrap();
    let text = map.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1) + "\0";
    let mut file = tempfile::tempfile().unwrap();
    // The file is left at its end, as some compositors do.
    file.write_all(text.as_bytes()).unwrap();
    keyboard.keymap(KeymapType::Xkb, text.len() as u32, file.as_fd());
}

fn note(request: EisRequest) -> Option<Got> {
    Some(match request {
        EisRequest::PointerMotionAbsolute(to) => Got::Pointer(to.dx_absolute, to.dy_absolute),
        EisRequest::Button(button) => Got::Button(button.button, button.state == ButtonState::Press),
        EisRequest::ScrollDelta(by) => Got::Scroll(by.dx, by.dy),
        EisRequest::KeyboardKey(key) => Got::Key(key.key, key.state == KeyState::Press),
        EisRequest::TextUtf8(text) => Got::Text(text.text),
        _ => return None,
    })
}

fn pointer() -> Vec<DeviceCapability> {
    vec![DeviceCapability::PointerAbsolute, DeviceCapability::Button, DeviceCapability::Scroll]
}

#[tokio::test]
async fn input_reaches_the_compositor_in_order() {
    let (compositor, socket) = compositor(vec![pointer(), vec![DeviceCapability::Keyboard]]);
    let input = Libei::connect(socket, false).await.unwrap();
    input.move_to(Point2D::new(12.5, 30.0)).unwrap();
    input.button(LEFT_BUTTON, true).unwrap();
    input.button(LEFT_BUTTON, false).unwrap();
    input.scroll(0.0, 60.0).unwrap();
    for key in input.keys(&KeyChord::parse("A", &["shift".into()]).unwrap()).unwrap() {
        input.key(key, true).unwrap();
    }
    let expected = [
        Got::Pointer(12.5, 30.0),
        Got::Button(LEFT_BUTTON, true),
        Got::Button(LEFT_BUTTON, false),
        Got::Scroll(0.0, 60.0),
        Got::Key(42, true),
        Got::Key(30, true),
    ];
    for input in expected {
        assert_eq!(compositor.next(), input);
    }
    assert_eq!(input.text_use('a'), TextUse::Never);
}

#[tokio::test]
async fn text_is_sent_where_the_compositor_takes_it() {
    let (compositor, socket) = compositor(vec![pointer(), vec![DeviceCapability::Keyboard], vec![DeviceCapability::Text]]);
    let input = Libei::connect(socket, false).await.unwrap();
    while input.text_use('a') != TextUse::Always {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    input.text("\u{e9}").unwrap();
    assert_eq!(compositor.next(), Got::Text("\u{e9}".into()));
}

#[tokio::test]
async fn input_is_refused_while_the_compositor_pauses_it() {
    let (compositor, socket) = compositor(vec![pointer(), vec![DeviceCapability::Keyboard]]);
    let input = Libei::connect(socket, false).await.unwrap();
    compositor.orders.send(Order::Pause).unwrap();
    while input.move_to(Point2D::new(1.0, 1.0)).is_ok() {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    assert!(input.button(LEFT_BUTTON, true).is_err());
    compositor.orders.send(Order::Resume).unwrap();
    while input.move_to(Point2D::new(2.0, 2.0)).is_err() {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    while compositor.next() != Got::Pointer(2.0, 2.0) {}
}

#[tokio::test]
async fn a_compositor_that_hangs_up_is_an_error() {
    let (server, client) = UnixStream::pair().unwrap();
    drop(server);
    assert!(Libei::connect(client, false).await.is_err());
}
