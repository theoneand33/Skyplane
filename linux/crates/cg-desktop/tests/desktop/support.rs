//! A desktop made of plain values, which does what it is told and writes down the input it gets.

use async_trait::async_trait;
use cg_core::desktop_control::WindowChange;
use cg_core::key_chord::{KeyChord, Modifier};
use cg_core::models::{DisplayDescriptor, Point2D, Rect2D, ScreenFrame};
use cg_core::ports::Installed;
use cg_desktop::apps::{Application, Programs, StartError};
use cg_desktop::input::{Input, InputError, TextUse};
use cg_desktop::paused::PausedApp;
use cg_desktop::windows::{Desktop, PointerPosition, Screen, Window, Windows};
use std::sync::Mutex;
use tokio::sync::watch;

pub const CTRL: u32 = 1000;
pub const SHIFT: u32 = 1001;

#[derive(Debug, Clone, PartialEq)]
pub enum Sent {
    Button(u32, bool),
    Key(u32, bool),
    Scroll(f64, f64),
    Text(String),
}

#[derive(Default)]
pub struct Desk {
    pub desktop: watch::Sender<Desktop>,
    pub pointer: watch::Sender<Option<PointerPosition>>,
    pub installed: Vec<Application>,
    /// The default browser, if the desktop tells.
    pub browser: Option<Application>,
    /// Where the pointer was at each input other than moves.
    pub sent: Mutex<Vec<(Sent, Option<Point2D>)>>,
    pub moves: Mutex<Vec<Point2D>>,
    pub opened: Mutex<Vec<String>>,
    /// The user holds the mouse: moves have no effect.
    pub pointer_is_stuck: bool,
    /// Another window comes to the front after this many keys.
    pub interrupt_after_keys: Option<usize>,
    /// Another window comes to the front as soon as the pointer moves.
    pub interrupt_on_move: bool,
    pub text_use: TextUse,
    /// Windows do not change when they are asked to.
    pub windows_are_stuck: bool,
}

impl Desk {
    pub fn new() -> Self {
        let desk = Self { installed: vec![app("org.kde.dolphin", "Dolphin"), app("org.kde.kate", "Kate")], ..Self::default() };
        desk.desktop.send_replace(Desktop {
            screens: vec![Screen { bounds: Rect2D::new(0.0, 0.0, 1920.0, 1080.0), scale: 1.0, name: None }],
            windows: vec![window("1", "org.kde.kate")],
            front: Some("1".into()),
            hides_stacking: false,
        });
        desk.pointer.send_replace(Some(Point2D::new(10.0, 10.0).into()));
        desk
    }

    pub fn show(&self, id: &str, app_id: &str) {
        self.desktop.send_modify(|desktop| {
            desktop.windows.retain(|window| window.id != id);
            desktop.windows.push(window(id, app_id));
            desktop.front = Some(id.into());
        });
    }

    pub fn sent(&self) -> Vec<Sent> {
        self.sent.lock().unwrap().iter().map(|(sent, _)| sent.clone()).collect()
    }

    fn note(&self, sent: Sent) -> Result<(), InputError> {
        self.sent.lock().unwrap().push((sent, self.pointer.borrow().map(|place| place.at)));
        Ok(())
    }
}

pub fn app(id: &str, name: &str) -> Application {
    Application { id: id.into(), names: vec![name.into()], command: vec![id.into()], window_class: None }
}

/// The list of a user who has paused these.
pub fn paused(apps: &[(&str, &str)]) -> watch::Sender<Vec<PausedApp>> {
    watch::Sender::new(apps.iter().map(|(id, name)| PausedApp::from(&app(id, name))).collect())
}

pub fn window(id: &str, app_id: &str) -> Window {
    let content = Rect2D::new(100.0, 100.0, 800.0, 600.0);
    Window {
        id: id.into(),
        app_id: app_id.into(),
        title: format!("Window {id}"),
        pid: Some(1),
        content: Some(content),
        is_minimized: false,
    }
}

/// A frame half as large as the screen it shows.
pub fn frame() -> ScreenFrame {
    ScreenFrame {
        sequence: 1,
        monotonic_ms: 0.0,
        display: DisplayDescriptor { id: 0, bounds: Rect2D::new(0.0, 0.0, 1920.0, 1080.0), scale_factor: 1.0, is_primary: true },
        image_width: 960,
        image_height: 540,
        jpeg: Vec::new().into(),
        perceptual_hash: 0,
        frontmost_app: "Kate".into(),
        frontmost_app_id: "org.kde.kate".into(),
        window_title: String::new(),
        ax_summary: String::new(),
        is_described: false,
        controls: None,
        ground: None,
        shades: None,
    }
}

#[async_trait]
impl Windows for Desk {
    fn desktop(&self) -> watch::Receiver<Desktop> {
        self.desktop.subscribe()
    }

    async fn activate(&self, window: &Window) {
        self.desktop.send_modify(|desktop| desktop.front = Some(window.id.clone()));
    }

    fn can(&self, change: WindowChange) -> bool {
        change != WindowChange::Minimize
    }

    async fn change(&self, window: &Window, change: WindowChange) {
        if self.windows_are_stuck {
            return;
        }
        self.desktop.send_modify(|desktop| match change {
            WindowChange::Close | WindowChange::Minimize => desktop.windows.retain(|open| open.id != window.id),
            WindowChange::Maximize | WindowChange::Restore => {
                let changed = desktop.windows.iter_mut().find(|open| open.id == window.id).unwrap();
                changed.content = Some(Rect2D::new(0.0, 0.0, 1920.0, 1040.0));
            }
        });
    }

    fn is_backdrop(&self, window: &Window) -> bool {
        window.app_id == "backdrop"
    }
}

impl Input for Desk {
    fn move_to(&self, to: Point2D) -> Result<(), InputError> {
        self.moves.lock().unwrap().push(to);
        if !self.pointer_is_stuck {
            self.pointer
                .send_modify(|place| *place = Some(place.map_or(to.into(), |before| PointerPosition { at: to, ..before })));
        }
        if self.interrupt_on_move {
            self.show("other", "org.kde.dolphin");
        }
        Ok(())
    }

    fn button(&self, button: u32, pressed: bool) -> Result<(), InputError> {
        self.note(Sent::Button(button, pressed))
    }

    fn scroll(&self, x: f64, y: f64) -> Result<(), InputError> {
        self.note(Sent::Scroll(x, y))
    }

    fn key(&self, key: u32, pressed: bool) -> Result<(), InputError> {
        self.note(Sent::Key(key, pressed))?;
        let presses = self.sent().iter().filter(|sent| matches!(sent, Sent::Key(_, true))).count();
        if self.interrupt_after_keys == Some(presses) {
            self.show("other", "org.kde.dolphin");
        }
        Ok(())
    }

    /// A layout with ASCII only: each key's code is that of its character.
    fn keys(&self, chord: &KeyChord) -> Option<Vec<u32>> {
        let key = match chord.key.as_str() {
            "return" => '\n',
            "tab" => '\t',
            "space" => ' ',
            key => key.chars().next().filter(char::is_ascii)?,
        };
        let modifiers = chord.modifiers.iter().map(|modifier| if *modifier == Modifier::MAIN { CTRL } else { SHIFT });
        Some(modifiers.chain([key.into()]).collect())
    }

    fn text_use(&self, _: char) -> TextUse {
        self.text_use
    }

    fn text(&self, text: &str) -> Result<(), InputError> {
        self.note(Sent::Text(text.into()))
    }
}

#[async_trait]
impl Programs for Desk {
    async fn find(&self, name: &str) -> Option<Application> {
        self.installed.iter().find(|app| app.name() == name).cloned()
    }

    async fn installed(&self, name: &str) -> Installed {
        self.find(name).await.map_or(Installed::None, |app| Installed::One(app.name().to_owned()))
    }

    async fn owner(&self, window_app_id: &str) -> Option<Application> {
        self.installed.iter().find(|app| app.owns(window_app_id)).cloned()
    }

    async fn start(&self, app: &Application) -> Result<(), StartError> {
        self.opened.lock().unwrap().push(app.id.clone());
        self.show("started", &app.id);
        Ok(())
    }

    async fn open_url(&self, url: &str) -> Result<(), StartError> {
        self.opened.lock().unwrap().push(url.into());
        Ok(())
    }

    async fn browser(&self) -> Option<Application> {
        self.browser.clone()
    }

    async fn notify(&self, _: &str, message: &str) -> Result<(), StartError> {
        self.opened.lock().unwrap().push(message.into());
        Ok(())
    }

    fn desktop(&self) -> Option<String> {
        Some("KDE".into())
    }
}
