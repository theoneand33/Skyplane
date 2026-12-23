//! Shortcuts that are claimed from a compositor.

use cg_desktop::hotkeys::{Answer, Claims, Edge, Hotkey, Keys, Wanted};
use protocol::vicinae_hotkey_manager_v1::{self as manager, Modifiers, VicinaeHotkeyManagerV1 as Manager};
use protocol::vicinae_hotkey_v1::{self as hotkey, DenyReason, RevokeReason, VicinaeHotkeyV1 as Bound};
use std::io::Write;
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::Duration;
use tokio::sync::{mpsc, watch};
use tokio::time::timeout;
use wayland_client::Connection;
use wayland_server::protocol::wl_keyboard::{self, KeymapFormat, WlKeyboard};
use wayland_server::protocol::wl_seat::{self, Capability, WlSeat};
use wayland_server::{Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, New, WEnum};
use xkbcommon::xkb;

#[allow(non_camel_case_types, non_upper_case_globals, unused, clippy::all, clippy::pedantic)]
mod protocol {
    use wayland_server;
    use wayland_server::protocol::*;

    pub mod __interfaces {
        use wayland_server::backend as wayland_backend;
        use wayland_server::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("src/wayland/protocols/vicinae-hotkey-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_server_code!("src/wayland/protocols/vicinae-hotkey-v1.xml");
}

/// What the compositor is to do with the shortcut on a key.
enum Act {
    Press(xkb::Keysym),
    Release(xkb::Keysym),
    Revoke(xkb::Keysym),
}

/// Has a German keyboard, and a shortcut of its own on Ctrl+Alt+Space.
#[derive(Default)]
struct Compositor {
    bound: Vec<(xkb::Keysym, Modifiers, Bound)>,
}

impl Compositor {
    fn run(mut self, socket: UnixStream, acts: &Receiver<Act>) {
        let mut display = Display::<Self>::new().unwrap();
        let mut handle = display.handle();
        handle.create_global::<Self, WlSeat, ()>(1, ());
        handle.create_global::<Self, Manager, ()>(1, ());
        handle.insert_client(socket, Arc::new(())).unwrap();
        loop {
            display.dispatch_clients(&mut self).unwrap();
            match acts.try_recv() {
                Ok(Act::Press(symbol)) => self.on(symbol).pressed(0, 0),
                Ok(Act::Release(symbol)) => self.on(symbol).released(0, 0),
                Ok(Act::Revoke(symbol)) => self.on(symbol).revoked(RevokeReason::Superseded, String::new()),
                Err(TryRecvError::Empty) => std::thread::sleep(Duration::from_millis(1)),
                Err(TryRecvError::Disconnected) => return,
            }
            display.flush_clients().unwrap();
        }
    }

    fn on(&self, symbol: xkb::Keysym) -> &Bound {
        &self.bound.iter().find(|(other, ..)| *other == symbol).expect("a shortcut on that key").2
    }
}

impl GlobalDispatch<WlSeat, ()> for Compositor {
    fn bind(_: &mut Self, _: &DisplayHandle, _: &Client, seat: New<WlSeat>, _: &(), init: &mut DataInit<'_, Self>) {
        init.init(seat, ()).capabilities(Capability::Keyboard);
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
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let german = xkb::Keymap::new_from_names(&context, "evdev", "pc105", "de", "", None, xkb::KEYMAP_COMPILE_NO_FLAGS);
        let mut text = german.unwrap().get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1).into_bytes();
        text.push(0);
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(&text).unwrap();
        init.init(id, ()).keymap(KeymapFormat::XkbV1, file.as_fd(), text.len() as u32);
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

impl GlobalDispatch<Manager, ()> for Compositor {
    fn bind(_: &mut Self, _: &DisplayHandle, _: &Client, manager: New<Manager>, _: &(), init: &mut DataInit<'_, Self>) {
        init.init(manager, ());
    }
}

impl Dispatch<Manager, ()> for Compositor {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &Manager,
        request: manager::Request,
        _: &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        let manager::Request::Bind { id, keysym, modifiers: WEnum::Value(held), .. } = request else { return };
        let (hotkey, symbol) = (init.init(id, ()), xkb::Keysym::new(keysym));
        let is_own = symbol == xkb::Keysym::space && held == Modifiers::Ctrl | Modifiers::Alt;
        if is_own || state.bound.iter().any(|(other, mods, _)| (*other, *mods) == (symbol, held)) {
            return hotkey.denied(DenyReason::AlreadyBound, String::new());
        }
        hotkey.bound();
        state.bound.push((symbol, held, hotkey));
    }
}

impl Dispatch<Bound, ()> for Compositor {
    fn request(
        state: &mut Self,
        _: &Client,
        hotkey: &Bound,
        _: hotkey::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        state.bound.retain(|(.., other)| other != hotkey);
    }
}

struct User {
    acts: Sender<Act>,
    wanted: watch::Sender<Wanted>,
    answers: mpsc::UnboundedReceiver<Vec<Answer>>,
    edges: mpsc::UnboundedReceiver<(Hotkey, Edge)>,
}

fn user(keys: Wanted) -> User {
    let (ours, theirs) = UnixStream::pair().unwrap();
    let (acts, inbox) = channel();
    std::thread::spawn(move || Compositor::default().run(theirs, &inbox));
    let claims = Claims::connect(Connection::from_socket(ours).unwrap()).unwrap().expect("the compositor has the protocol");
    let (wanted, wants) = watch::channel(keys);
    let (answered, answers) = mpsc::unbounded_channel();
    let (pressed, edges) = mpsc::unbounded_channel();
    tokio::spawn(claims.follow(wants, Keys::new(pressed), move |all| answered.send(all).unwrap()));
    User { acts, wanted, answers, edges }
}

impl User {
    /// How the keys are shown, and whether they are Skyplane's.
    async fn answers(&mut self) -> Vec<(String, bool)> {
        let answers = timeout(Duration::from_secs(5), self.answers.recv()).await.expect("no answer").unwrap();
        answers.into_iter().map(|answer| (answer.shown, answer.is_granted)).collect()
    }

    async fn edge(&mut self) -> (Hotkey, Edge) {
        timeout(Duration::from_secs(5), self.edges.recv()).await.expect("nothing was pressed").unwrap()
    }

    fn act(&self, act: Act) {
        self.acts.send(act).unwrap();
    }
}

fn shown(all: &[(&str, bool)]) -> Vec<(String, bool)> {
    all.iter().map(|(keys, is_granted)| ((*keys).to_owned(), *is_granted)).collect()
}

#[tokio::test]
async fn shortcuts_are_claimed_and_pressed() {
    // A German keyboard has Z where the US one has Y.
    let keys = [(Hotkey::Voice, "ctrl+space"), (Hotkey::Composer, "ctrl+shift+y"), (Hotkey::Stop, "ctrl+alt+space")];
    let mut user = user(keys.map(|(key, keys)| (key, keys.into())).into());
    assert_eq!(user.answers().await, shown(&[("Ctrl+Space", true), ("Ctrl+Shift+Z", true), ("Ctrl+Alt+Space", false)]));

    user.act(Act::Press(xkb::Keysym::z));
    assert_eq!(user.edge().await, (Hotkey::Composer, Edge::Pressed { release_follows: true }));
    user.act(Act::Release(xkb::Keysym::z));
    assert!(matches!(user.edge().await, (Hotkey::Composer, Edge::Released { .. })));

    user.act(Act::Revoke(xkb::Keysym::space));
    assert_eq!(user.answers().await, shown(&[("Ctrl+Space", false), ("Ctrl+Shift+Z", true), ("Ctrl+Alt+Space", false)]));
}

#[tokio::test]
async fn a_held_key_goes_up_when_the_compositor_takes_it_back_or_ends() {
    let mut user = user(vec![(Hotkey::Voice, "ctrl+space".into()), (Hotkey::Stop, "super+f5".into())]);
    user.answers().await;
    user.act(Act::Press(xkb::Keysym::space));
    user.edge().await;
    user.act(Act::Revoke(xkb::Keysym::space));
    assert!(matches!(user.edge().await, (Hotkey::Voice, Edge::Released { .. })));

    user.act(Act::Press(xkb::Keysym::F5));
    user.edge().await;
    user.acts = channel().0;
    assert!(matches!(user.edge().await, (Hotkey::Stop, Edge::Released { .. })));
}

#[tokio::test]
async fn new_keys_replace_the_old_ones() {
    let mut user = user(vec![(Hotkey::Voice, "ctrl+space".into())]);
    user.answers().await;
    user.act(Act::Press(xkb::Keysym::space));
    user.edge().await;

    // The key that is held then never goes up for Skyplane.
    user.wanted.send(vec![(Hotkey::Stop, "ctrl+space".into()), (Hotkey::Voice, "super+f5".into())]).unwrap();
    assert!(matches!(user.edge().await, (Hotkey::Voice, Edge::Released { .. })));
    assert_eq!(user.answers().await, shown(&[("Ctrl+Space", true), ("Super+F5", true)]), "the old keys are free again");
    user.act(Act::Press(xkb::Keysym::space));
    assert!(matches!(user.edge().await, (Hotkey::Stop, Edge::Pressed { .. })));
}
