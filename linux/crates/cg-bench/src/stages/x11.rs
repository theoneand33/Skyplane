//! A desktop on an X11 display, for measuring with real windows under Xvfb.

use crate::Failure;
use async_trait::async_trait;
use cg_core::clock::monotonic_ms;
use cg_core::coordinates::ImageMapping;
use cg_core::key_chord::{KeyChord, Modifier};
use cg_core::models::{Point2D, Rect2D};
use cg_core::ports::SharingError;
use cg_desktop::accessibility::{AtSpi, Inspector, Outline};
use cg_desktop::apps::System;
use cg_desktop::capture::{PICTURES_PER_SECOND, Picture, Pictures, PixelOrder, RawPicture, Screen};
use cg_desktop::input::{Input, InputError, LEFT_BUTTON, TextUse};
use cg_desktop::session::{Access, Gate, Grant};
use cg_desktop::windows::{Desktop, PointerPosition, Screen as Monitor, Window, Windows};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::sync::watch;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    AtomEnum, BUTTON_PRESS_EVENT, BUTTON_RELEASE_EVENT, ConnectionExt as _, ImageFormat, KEY_PRESS_EVENT, KEY_RELEASE_EVENT,
    MOTION_NOTIFY_EVENT, Window as WindowId,
};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;

const CONTROL: u32 = 0xffe3;

/// A key that went down or came up.
#[derive(Clone, Copy)]
pub struct Stroke {
    pub at_ms: f64,
    pub pressed: bool,
    pub is_control: bool,
}

/// A text that was given to a field without the keyboard.
#[derive(Clone, Copy)]
pub struct Set {
    pub from_ms: f64,
    pub to_ms: f64,
    /// Whether the field told that it has it.
    pub is_there: bool,
}

#[derive(Clone)]
pub struct X11(Arc<Inner>);

struct Inner {
    connection: RustConnection,
    root: WindowId,
    size: (u16, u16),
    /// The symbol without Shift of each key, from the lowest code on.
    symbols: Vec<u32>,
    first_code: u8,
    desktop: watch::Sender<Desktop>,
    pointer: watch::Sender<Option<PointerPosition>>,
    pictures: watch::Sender<Option<Arc<Picture>>>,
    strokes: Mutex<Vec<Stroke>>,
    set: Mutex<Vec<Set>>,
}

impl X11 {
    pub fn open() -> Result<Self, Failure> {
        let (connection, number) = x11rb::connect(None)?;
        let setup = connection.setup();
        let screen = &setup.roots[number];
        let (root, size) = (screen.root, (screen.width_in_pixels, screen.height_in_pixels));
        let first_code = setup.min_keycode;
        let keys = connection.get_keyboard_mapping(first_code, setup.max_keycode - first_code + 1)?.reply()?;
        let symbols = keys.keysyms.chunks(keys.keysyms_per_keycode.into()).map(|key| key[0]).collect();
        let inner = Inner {
            connection,
            root,
            size,
            symbols,
            first_code,
            desktop: watch::Sender::default(),
            pointer: watch::Sender::default(),
            pictures: watch::Sender::default(),
            strokes: Mutex::default(),
            set: Mutex::default(),
        };
        inner.desktop.send_replace(inner.look()?);
        let desk = Self(Arc::new(inner));
        std::thread::spawn({
            let desk = desk.clone();
            move || desk.follow()
        });
        Ok(desk)
    }

    /// The keys since the last call.
    pub fn strokes(&self) -> Vec<Stroke> {
        std::mem::take(&mut *self.0.strokes.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// The same for texts without the keyboard.
    pub fn set(&self) -> Vec<Set> {
        std::mem::take(&mut *self.0.set.lock().unwrap_or_else(PoisonError::into_inner))
    }

    pub fn title(&self) -> String {
        self.0.look().ok().and_then(|desktop| desktop.windows.into_iter().next()).map(|window| window.title).unwrap_or_default()
    }

    /// Presses the key with this symbol, past Skyplane.
    pub fn press(&self, symbol: u32) -> Result<(), Failure> {
        let code = self.0.code(symbol).ok_or("The keyboard lacks a key.")?;
        for pressed in [true, false] {
            self.key(code, pressed).map_err(|error| error.0)?;
        }
        Ok(())
    }

    /// Like a compositor: a picture only if something changed, and no faster than asked for.
    fn follow(&self) {
        let (width, height) = self.0.size;
        let mut shown = Vec::new();
        loop {
            if let Ok(desktop) = self.0.look() {
                self.0.desktop.send_if_modified(|now| {
                    let is_new = *now != desktop;
                    *now = desktop;
                    is_new
                });
            }
            let taken_at = monotonic_ms();
            let image = self.0.connection.get_image(ImageFormat::Z_PIXMAP, self.0.root, 0, 0, width, height, u32::MAX);
            let Some(image) = image.ok().and_then(|image| image.reply().ok()) else { return };
            if image.data != shown {
                shown = image.data;
                let (width, height) = (u32::from(width), u32::from(height));
                let raw = RawPicture { width, height, stride: width as usize * 4, order: PixelOrder::Bgrx, pixels: &shown };
                self.0.pictures.send_replace(Picture::new(raw, taken_at).map(Arc::new));
            }
            std::thread::sleep(Duration::from_millis(1_000 / u64::from(PICTURES_PER_SECOND)));
        }
    }
}

impl Inner {
    /// The window that has the keyboard is the only one that counts here.
    fn look(&self) -> Result<Desktop, Failure> {
        let connection = &self.connection;
        let atom = |name: &[u8]| Ok::<_, Failure>(connection.intern_atom(false, name)?.reply()?.atom);
        let property = |window, name: &[u8]| {
            Ok::<_, Failure>(connection.get_property(false, window, atom(name)?, AtomEnum::ANY, 0, 256)?.reply()?)
        };
        let number = |window, name| Ok::<_, Failure>(property(window, name)?.value32().and_then(|mut all| all.next()));
        let front = number(self.root, b"_NET_ACTIVE_WINDOW")?.filter(|id| *id != 0).ok_or("No window has the keyboard.")?;
        let place = connection.get_geometry(front)?.reply()?;
        let corner = connection.translate_coordinates(front, self.root, 0, 0)?.reply()?;
        let window = Window {
            id: front.to_string(),
            app_id: "bench".into(),
            title: String::from_utf8_lossy(&property(front, b"_NET_WM_NAME")?.value).into_owned(),
            pid: number(front, b"_NET_WM_PID")?,
            content: Some(Rect2D::new(corner.dst_x.into(), corner.dst_y.into(), place.width.into(), place.height.into())),
            ..Window::default()
        };
        let bounds = Rect2D::new(0.0, 0.0, self.size.0.into(), self.size.1.into());
        Ok(Desktop {
            screens: vec![Monitor { bounds, scale: 1.0, name: None }],
            front: Some(window.id.clone()),
            windows: vec![window],
            hides_stacking: false,
        })
    }

    fn code(&self, symbol: u32) -> Option<u32> {
        let index = self.symbols.iter().position(|known| *known == symbol)?;
        Some(u32::from(self.first_code) + index as u32)
    }

    fn fake(&self, kind: u8, detail: u8, at: Point2D) -> Result<(), InputError> {
        let failed = |error: &dyn std::fmt::Display| InputError(error.to_string());
        self.connection
            .xtest_fake_input(kind, detail, 0, self.root, at.x.round() as i16, at.y.round() as i16, 0)
            .map_err(|error| failed(&error))?;
        // The answer comes once the event before it was carried out.
        let place = self.connection.query_pointer(self.root).map_err(|error| failed(&error))?;
        let place = place.reply().map_err(|error| failed(&error))?;
        self.pointer.send_replace(Some(Point2D::new(place.root_x.into(), place.root_y.into()).into()));
        Ok(())
    }
}

#[async_trait]
impl Gate for X11 {
    async fn open(&self) -> Result<Access, SharingError> {
        let inspector = AtSpi::connect().await.map_err(|error| SharingError(error.to_string()))?;
        Ok(Access {
            windows: Arc::new(self.clone()),
            pointer: self.0.pointer.subscribe(),
            input: Arc::new(self.clone()),
            screen: Arc::new(self.clone()),
            inspector: Arc::new(Timed { inspector, desk: self.clone() }),
            programs: Arc::new(System::default()),
            media: None,
            user_input: None,
            grant: Box::new(Always),
        })
    }
}

/// Notes when a field gets a text.
struct Timed {
    inspector: AtSpi,
    desk: X11,
}

#[async_trait]
impl Inspector for Timed {
    async fn password_has_focus(&self) -> bool {
        self.inspector.password_has_focus().await
    }

    async fn outline(&self, window: &Window, picture: ImageMapping<'_>) -> Outline {
        self.inspector.outline(window, picture).await
    }

    async fn selection(&self) -> Option<(String, bool)> {
        self.inspector.selection().await
    }

    async fn replace_text(&self, field: &str, text: &str, only_over: Option<&str>) -> Option<String> {
        let from_ms = monotonic_ms();
        let old = self.inspector.replace_text(field, text, only_over).await;
        let set = Set { from_ms, to_ms: monotonic_ms(), is_there: old.is_some() };
        self.desk.0.set.lock().unwrap_or_else(PoisonError::into_inner).push(set);
        old
    }
}

struct Always;

#[async_trait]
impl Grant for Always {
    async fn ended(&self) {
        std::future::pending().await
    }

    async fn close(&self) {}
}

#[async_trait]
impl Windows for X11 {
    fn desktop(&self) -> watch::Receiver<Desktop> {
        self.0.desktop.subscribe()
    }

    async fn activate(&self, _: &Window) {}
}

impl Screen for X11 {
    fn pictures(&self, _: Rect2D) -> Option<Pictures> {
        Some(self.0.pictures.subscribe())
    }
}

impl Input for X11 {
    fn move_to(&self, to: Point2D) -> Result<(), InputError> {
        self.0.fake(MOTION_NOTIFY_EVENT, 0, to)
    }

    fn button(&self, button: u32, pressed: bool) -> Result<(), InputError> {
        let detail = if button == LEFT_BUTTON { 1 } else { 3 };
        self.0.fake(if pressed { BUTTON_PRESS_EVENT } else { BUTTON_RELEASE_EVENT }, detail, Point2D::new(0.0, 0.0))
    }

    fn scroll(&self, _: f64, _: f64) -> Result<(), InputError> {
        Err(InputError("Nothing is scrolled here.".into()))
    }

    fn key(&self, code: u32, pressed: bool) -> Result<(), InputError> {
        let stroke = Stroke { at_ms: monotonic_ms(), pressed, is_control: self.0.code(CONTROL) == Some(code) };
        self.0.strokes.lock().unwrap_or_else(PoisonError::into_inner).push(stroke);
        let code = u8::try_from(code).map_err(|error| InputError(error.to_string()))?;
        self.0.fake(if pressed { KEY_PRESS_EVENT } else { KEY_RELEASE_EVENT }, code, Point2D::new(0.0, 0.0))
    }

    /// Small letters and the space, also with Ctrl.
    fn keys(&self, chord: &KeyChord) -> Option<Vec<u32>> {
        let symbol = match chord.key.as_bytes() {
            [letter @ (b'a'..=b'z' | b' ')] => u32::from(*letter),
            _ => return None,
        };
        let held = if chord.modifiers.contains(&Modifier::MAIN) { Some(self.0.code(CONTROL)?) } else { None };
        Some(held.into_iter().chain([self.0.code(symbol)?]).collect())
    }

    fn text_use(&self, _: char) -> TextUse {
        TextUse::Never
    }

    fn text(&self, _: &str) -> Result<(), InputError> {
        Err(InputError("Text goes as keys here.".into()))
    }
}
