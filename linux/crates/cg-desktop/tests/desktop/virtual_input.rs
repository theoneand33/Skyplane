//! The pointer and the keyboard that Skyplane adds, with a program that plays Hyprland's part.

use cg_core::key_chord::KeyChord;
use cg_desktop::input::{Input, Keymap, TextUse, VirtualInput};
use std::fs::File;
use std::io::Write;
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use wayland_client::Connection;
use wayland_protocols_misc::zwp_virtual_keyboard_v1::server::zwp_virtual_keyboard_manager_v1::{
    self as keyboards, ZwpVirtualKeyboardManagerV1 as Keyboards,
};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::server::zwp_virtual_keyboard_v1::{
    self as keyboard, ZwpVirtualKeyboardV1 as Keyboard,
};
use wayland_protocols_wlr::virtual_pointer::v1::server::zwlr_virtual_pointer_manager_v1::{
    self as pointers, ZwlrVirtualPointerManagerV1 as Pointers,
};
use wayland_protocols_wlr::virtual_pointer::v1::server::zwlr_virtual_pointer_v1::{self as pointer, ZwlrVirtualPointerV1};
use wayland_server::backend::ObjectId;
use wayland_server::protocol::wl_keyboard::{self, KeymapFormat, WlKeyboard};
use wayland_server::protocol::wl_seat::{self, Capability, WlSeat};
use wayland_server::{Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, New, Resource};
use xkbcommon::xkb;

#[derive(Default)]
struct Arrived {
    /// What an input method made of the keys.
    text: String,
    /// How far down.
    scrolled: f64,
}

#[derive(Default)]
struct Compositor {
    /// The last layout of each keyboard.
    layouts: Vec<(ObjectId, String)>,
    /// The keyboard that was used last, with the layout that the input method knows of it. It hears of another one only
    /// when another keyboard is used.
    in_use: Option<(ObjectId, String)>,
    arrived: Arc<Mutex<Arrived>>,
}

impl Compositor {
    fn run(mut self, socket: UnixStream) {
        let mut display = Display::<Self>::new().unwrap();
        let mut handle = display.handle();
        handle.create_global::<Self, WlSeat, ()>(1, ());
        handle.create_global::<Self, Keyboards, ()>(1, ());
        handle.create_global::<Self, Pointers, ()>(2, ());
        let client = handle.insert_client(socket, Arc::new(())).unwrap();
        while handle.backend_handle().get_client_data(client.id()).is_ok() {
            display.dispatch_clients(&mut self).unwrap();
            display.flush_clients().unwrap();
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn press(&mut self, keyboard: &ObjectId, key: u32) {
        if self.in_use.as_ref().is_none_or(|(used, _)| used != keyboard) {
            let layout = self.layouts.iter().rfind(|(owner, _)| owner == keyboard).expect("a layout before a key");
            self.in_use = Some(layout.clone());
        }
        let layout = self.in_use.as_ref().unwrap().1.clone();
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let map =
            xkb::Keymap::new_from_string(&context, layout, xkb::KEYMAP_FORMAT_TEXT_V1, xkb::KEYMAP_COMPILE_NO_FLAGS).unwrap();
        self.arrived.lock().unwrap().text += &xkb::State::new(&map).key_get_utf8(xkb::Keycode::new(key + 8));
    }
}

impl GlobalDispatch<WlSeat, ()> for Compositor {
    fn bind(_: &mut Self, _: &DisplayHandle, _: &Client, new: New<WlSeat>, _: &(), init: &mut DataInit<'_, Self>) {
        init.init(new, ()).capabilities(Capability::Keyboard);
    }
}

impl GlobalDispatch<Keyboards, ()> for Compositor {
    fn bind(_: &mut Self, _: &DisplayHandle, _: &Client, new: New<Keyboards>, _: &(), init: &mut DataInit<'_, Self>) {
        init.init(new, ());
    }
}

impl GlobalDispatch<Pointers, ()> for Compositor {
    fn bind(_: &mut Self, _: &DisplayHandle, _: &Client, new: New<Pointers>, _: &(), init: &mut DataInit<'_, Self>) {
        init.init(new, ());
    }
}

impl Dispatch<WlSeat, ()> for Compositor {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WlSeat,
        request: wl_seat::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        let wl_seat::Request::GetKeyboard { id } = request else { return };
        let mut layout = Keymap::default_text().unwrap().into_bytes();
        layout.push(0);
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(&layout).unwrap();
        init.init(id, ()).keymap(KeymapFormat::XkbV1, file.as_fd(), layout.len() as u32);
    }
}

impl Dispatch<WlKeyboard, ()> for Compositor {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WlKeyboard,
        _: wl_keyboard::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}

impl Dispatch<Keyboards, ()> for Compositor {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &Keyboards,
        request: keyboards::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let keyboards::Request::CreateVirtualKeyboard { id, .. } = request {
            init.init(id, ());
        }
    }
}

impl Dispatch<Pointers, ()> for Compositor {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &Pointers,
        request: pointers::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let pointers::Request::CreateVirtualPointer { id, .. } = request {
            init.init(id, ());
        }
    }
}

impl Dispatch<Keyboard, ()> for Compositor {
    fn request(
        state: &mut Self,
        _: &Client,
        keyboard: &Keyboard,
        request: keyboard::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        match request {
            keyboard::Request::Keymap { fd, size, .. } => {
                let layout = Keymap::read_text(&File::from(fd), size).unwrap();
                state.layouts.push((keyboard.id(), layout));
            }
            keyboard::Request::Key { key, state: 1, .. } => state.press(&keyboard.id(), key),
            _ => {}
        }
    }
}

impl Dispatch<ZwlrVirtualPointerV1, ()> for Compositor {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ZwlrVirtualPointerV1,
        request: pointer::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let pointer::Request::Axis { value, .. } = request {
            state.arrived.lock().unwrap().scrolled += value;
        }
    }
}

fn input() -> (VirtualInput, Arc<Mutex<Arrived>>) {
    let (ours, theirs) = UnixStream::pair().unwrap();
    let compositor = Compositor::default();
    let arrived = compositor.arrived.clone();
    std::thread::spawn(move || compositor.run(theirs));
    (VirtualInput::on(Connection::from_socket(ours).unwrap()).unwrap().expect("the compositor has the protocols"), arrived)
}

async fn until(is_there: impl Fn() -> bool) {
    let waited = async {
        while !is_there() {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    };
    // What is missing shows in the comparison that follows.
    let _ = tokio::time::timeout(Duration::from_secs(5), waited).await;
}

/// "Ünïcode" arrived as "ncode", because Fcitx went on with the layout that the keyboard had first.
#[tokio::test]
async fn an_input_method_gets_the_letters_that_the_layout_lacks() {
    let (input, arrived) = input();
    let text = "ünïcode café — ñ → naïve";
    for c in text.chars() {
        match input.keys(&KeyChord { key: c.to_string(), modifiers: [].into() }) {
            Some(keys) => keys.iter().for_each(|key| [true, false].iter().for_each(|down| input.key(*key, *down).unwrap())),
            None => {
                assert_eq!(input.text_use(c), TextUse::MissingKeys, "{c}");
                input.text(&c.to_string()).unwrap();
            }
        }
    }
    until(|| arrived.lock().unwrap().text.chars().count() >= text.chars().count()).await;
    assert_eq!(arrived.lock().unwrap().text, text);
}

/// Browsers go up to twelve points for each unit.
#[tokio::test]
async fn no_application_scrolls_further_than_asked() {
    let (input, arrived) = input();
    input.scroll(0.0, 120.0).unwrap();
    input.scroll(0.0, 60.0).unwrap();
    until(|| arrived.lock().unwrap().scrolled >= 15.0).await;
    assert_eq!(arrived.lock().unwrap().scrolled, 15.0);
}
