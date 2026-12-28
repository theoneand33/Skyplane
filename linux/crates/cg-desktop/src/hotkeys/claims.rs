//! Shortcuts through a Wayland protocol in which the program itself chooses the keys. Hyprland has it from 0.56.
//! Its portal for shortcuts never gives them any keys.

use super::portal::description;
use super::{Hotkey, Keys, Wanted};
use crate::identity::APP_ID;
use crate::input::{Keymap, positions};
use crate::wayland::protocols::hotkey::client::vicinae_hotkey_manager_v1::{Modifiers, VicinaeHotkeyManagerV1 as Manager};
use crate::wayland::protocols::hotkey::client::vicinae_hotkey_v1::{self as claim, VicinaeHotkeyV1};
use crate::wayland::{dispatch, offers};
use cg_core::key_chord::{KeyChord, Modifier};
use std::collections::HashMap;
use std::io::Error;
use std::pin::pin;
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_keyboard::{self, KeymapFormat, WlKeyboard};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_seat::{self, Capability, WlSeat};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop};
use xkbcommon::xkb::{Keysym, keysym_to_utf32};

/// What became of one of the wanted shortcuts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub key: Hotkey,
    /// As they were wanted.
    pub keys: String,
    /// The keys in the user's words, after what is printed on their keyboard.
    pub shown: String,
    pub is_granted: bool,
}

/// The connection through which the shortcuts are claimed.
pub struct Claims {
    connection: Connection,
    queue: EventQueue<Follower>,
    follower: Follower,
    manager: Manager,
    reports: mpsc::UnboundedReceiver<(Slot, Report)>,
}

struct Follower {
    reports: mpsc::UnboundedSender<(Slot, Report)>,
    /// What each key types by itself.
    symbols: Option<HashMap<u32, Keysym>>,
}

/// Which claim an event belongs to: they are all made anew when the user changes a shortcut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Slot {
    turn: u64,
    place: usize,
}

#[derive(Debug, Clone, Copy)]
enum Report {
    Granted,
    /// Or taken back.
    Refused,
    Pressed,
    Released,
}

struct Claim {
    answer: Answer,
    /// `None` if no key could be asked for.
    hotkey: Option<VicinaeHotkeyV1>,
    is_answered: bool,
    is_down: bool,
}

impl Claim {
    /// Also for a held key of which the compositor will say no more.
    fn let_go(&mut self, keys: &mut Keys) {
        if std::mem::take(&mut self.is_down) {
            keys.release(self.answer.key, Instant::now());
        }
    }
}

impl Claims {
    /// `None` if the compositor lacks the protocol.
    pub fn connect(connection: Connection) -> Result<Option<Self>, Error> {
        let (globals, mut queue) = registry_queue_init::<Follower>(&connection).map_err(Error::other)?;
        if !offers(&globals, Manager::interface().name) {
            return Ok(None);
        }
        let to_us = queue.handle();
        let _seat: WlSeat = globals.bind(&to_us, 1..=1, ()).map_err(Error::other)?;
        let manager = globals.bind(&to_us, 1..=1, ()).map_err(Error::other)?;
        let (sender, reports) = mpsc::unbounded_channel();
        let mut follower = Follower { reports: sender, symbols: None };
        // The compositor says that there is a keyboard, and then sends its layout.
        for _ in 0..2 {
            queue.roundtrip(&mut follower).map_err(Error::other)?;
        }
        if follower.symbols.is_none() {
            follower.symbols = Keymap::default_text().and_then(Keymap::plain_symbols);
        }
        Ok(Some(Self { connection, queue, follower, manager, reports }))
    }

    /// Claims what is wanted, anew whenever that changes, and passes on the presses to `keys`. `answered` is told
    /// about all of them at once, and again when the compositor takes one back. Returns once nobody wants any more.
    pub async fn follow(
        self,
        mut wanted: watch::Receiver<Wanted>,
        mut keys: Keys,
        answered: impl Fn(Vec<Answer>),
    ) -> Result<(), Error> {
        let Self { connection, queue, follower, manager, mut reports } = self;
        let symbols = follower.symbols.clone().unwrap_or_default();
        let to_us = queue.handle();
        let mut events = pin!(dispatch(connection.clone(), queue, follower));
        for turn in 0.. {
            let mut claims: Vec<Claim> = Vec::new();
            for (place, (key, chord)) in wanted.borrow_and_update().iter().enumerate() {
                let found = find(chord, &symbols);
                let shown = found.as_ref().map_or_else(|| chord.clone(), |(shown, ..)| shown.clone());
                let hotkey = found.map(|(_, symbol, held)| {
                    let slot = Slot { turn, place };
                    manager.bind(symbol.raw(), held, None, APP_ID.into(), description(*key).into(), &to_us, slot)
                });
                let is_answered = hotkey.is_none();
                let answer = Answer { key: *key, keys: chord.clone(), shown, is_granted: false };
                claims.push(Claim { answer, hotkey, is_answered, is_down: false });
            }
            // If it fails, reading the events does too.
            let _ = connection.flush();
            tell(&claims, &answered);
            let ended = loop {
                let (slot, report) = tokio::select! {
                    ended = &mut events => break Some(ended.map(|never| match never {})),
                    changed = wanted.changed() => break changed.err().map(|_| Ok(())),
                    Some(report) = reports.recv() => report,
                };
                let Some(claim) = claims.get_mut(slot.place).filter(|_| slot.turn == turn) else { continue };
                match report {
                    Report::Pressed => {
                        claim.is_down = true;
                        keys.press(claim.answer.key, true, Instant::now());
                    }
                    Report::Released => claim.let_go(&mut keys),
                    Report::Granted | Report::Refused => {
                        claim.let_go(&mut keys);
                        claim.is_answered = true;
                        claim.answer.is_granted = matches!(report, Report::Granted);
                        tell(&claims, &answered);
                    }
                }
            };
            for mut claim in claims {
                claim.let_go(&mut keys);
                claim.hotkey.inspect(VicinaeHotkeyV1::destroy);
            }
            if let Some(ended) = ended {
                return ended;
            }
        }
        Ok(())
    }
}

/// Once every claim has its answer.
fn tell(claims: &[Claim], answered: impl Fn(Vec<Answer>)) {
    if !claims.is_empty() && claims.iter().all(|claim| claim.is_answered) {
        answered(claims.iter().map(|claim| claim.answer.clone()).collect());
    }
}

/// How to show these keys, and how to ask for them: by what the key types on the user's layout.
fn find(keys: &str, symbols: &HashMap<u32, Keysym>) -> Option<(String, Keysym, Modifiers)> {
    let chord = KeyChord::parse(keys, &[])?;
    let symbol = *symbols.get(&positions::code(&chord.key)?)?;
    let mut held = Modifiers::empty();
    let mut shown = String::new();
    let names = [
        (Modifier::Ctrl, Modifiers::Ctrl, "Ctrl+"),
        (Modifier::Alt, Modifiers::Alt, "Alt+"),
        (Modifier::Shift, Modifiers::Shift, "Shift+"),
        (Modifier::Meta, Modifiers::Super, "Super+"),
    ];
    for (_, flag, name) in names.into_iter().filter(|(modifier, ..)| chord.modifiers.contains(modifier)) {
        held |= flag;
        shown.push_str(name);
    }
    match char::from_u32(keysym_to_utf32(symbol)).filter(|c| !c.is_control() && !c.is_whitespace()) {
        Some(typed) => shown.extend(typed.to_uppercase()),
        None => {
            let mut name = chord.key.chars();
            shown.extend(name.next()?.to_uppercase().chain(name));
        }
    }
    Some((shown, symbol, held))
}

delegate_noop!(Follower: Manager);

impl Dispatch<WlRegistry, GlobalListContents> for Follower {
    fn event(_: &mut Self, _: &WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {
    }
}

impl Dispatch<WlSeat, ()> for Follower {
    fn event(_: &mut Self, seat: &WlSeat, event: wl_seat::Event, _: &(), _: &Connection, queue: &QueueHandle<Self>) {
        if let wl_seat::Event::Capabilities { capabilities: WEnum::Value(has) } = event
            && has.contains(Capability::Keyboard)
        {
            seat.get_keyboard(queue, ());
        }
    }
}

impl Dispatch<WlKeyboard, ()> for Follower {
    fn event(state: &mut Self, _: &WlKeyboard, event: wl_keyboard::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_keyboard::Event::Keymap { format: WEnum::Value(KeymapFormat::XkbV1), fd, size } = event
            && state.symbols.is_none()
        {
            state.symbols = Keymap::read_text(&fd, size).and_then(Keymap::plain_symbols);
        }
    }
}

impl Dispatch<VicinaeHotkeyV1, Slot> for Follower {
    fn event(state: &mut Self, _: &VicinaeHotkeyV1, event: claim::Event, slot: &Slot, _: &Connection, _: &QueueHandle<Self>) {
        let report = match event {
            claim::Event::Bound => Report::Granted,
            claim::Event::Denied { .. } | claim::Event::Revoked { .. } => Report::Refused,
            claim::Event::Pressed { .. } => Report::Pressed,
            claim::Event::Released { .. } => Report::Released,
        };
        // The receiver is gone only once nobody follows any more.
        let _ = state.reports.send((*slot, report));
    }
}
