//! A desktop with one window. It answers like KWin: pictures come when something changes and no
//! faster than asked for, and the pointer is reported a moment after it moved.

use crate::delays::{self, ANIMATION, OUTLINE, PASSWORD_CHECK, POINTER_REPORT, REACTION};
use crate::picture::Canvas;
use async_trait::async_trait;
use cg_core::clock::monotonic_ms;
use cg_core::controls::{Control, Controls};
use cg_core::coordinates::ImageMapping;
use cg_core::key_chord::KeyChord;
use cg_core::models::{Point2D, Rect2D};
use cg_core::ports::SharingError;
use cg_desktop::accessibility::{self, Element};
use cg_desktop::apps::{Application, Programs, StartError};
use cg_desktop::capture::{Inspector, Outline, PICTURES_PER_SECOND, Picture, Pictures, Screen};
use cg_desktop::input::{Input, InputError, TextUse};
use cg_desktop::session::{Access, Gate, Grant};
use cg_desktop::windows::{Desktop, Screen as Monitor, Window, Windows};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::runtime::Handle;
use tokio::sync::{Notify, watch};

const SIZE: (u32, u32) = (1920, 1080);
const WINDOW: Rect2D = Rect2D { x: 96.0, y: 54.0, width: 1728.0, height: 918.0 };
const TOOLS: [&str; 6] = ["Save", "Bold", "Italic", "Underline", "Undo change", "Print"];

/// Where a tool's button is, in points.
pub fn tool(name: &str) -> Rect2D {
    let index = TOOLS.iter().position(|tool| *tool == name).expect("a tool of the window");
    Rect2D::new(120.0 + index as f64 * 110.0, 62.0, 96.0, 40.0)
}

/// What Cloudglide did to the desktop, and when.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Did {
    Click(Point2D),
    Scroll(f64),
    Key,
}

#[derive(Clone)]
pub struct Desk(Arc<Inner>);

struct Inner {
    runtime: Handle,
    desktop: watch::Sender<Desktop>,
    pointer: watch::Sender<Option<Point2D>>,
    /// Where the pointer is, before anyone is told.
    place: Mutex<Point2D>,
    canvas: Mutex<Canvas>,
    pictures: watch::Sender<Option<Arc<Picture>>>,
    damaged: Notify,
    did: Mutex<Vec<Did>>,
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Desk {
    /// Must be called within a Tokio runtime.
    pub fn new() -> Self {
        let bounds = Rect2D::new(0.0, 0.0, f64::from(SIZE.0), f64::from(SIZE.1));
        let content = Some(WINDOW);
        let window =
            Window { id: "editor".into(), app_id: "org.kde.kwrite".into(), title: "Draft".into(), pid: Some(1), content };
        let desktop = Desktop {
            screens: vec![Monitor { bounds, scale: 1.0, name: None }],
            windows: vec![window],
            front: Some("editor".into()),
            ..Desktop::default()
        };
        let start = Point2D::new(960.0, 700.0);
        let mut canvas = Canvas::screen(SIZE.0, SIZE.1);
        for tool in TOOLS.map(tool) {
            canvas.fill(share(tool), 160);
        }
        let desk = Self(Arc::new(Inner {
            runtime: Handle::current(),
            desktop: watch::Sender::new(desktop),
            pointer: watch::Sender::new(Some(start)),
            place: Mutex::new(start),
            canvas: Mutex::new(canvas),
            pictures: watch::Sender::new(None),
            damaged: Notify::new(),
            did: Mutex::default(),
        }));
        desk.0.damaged.notify_one();
        tokio::spawn(show(Arc::downgrade(&desk.0)));
        desk
    }

    /// What was done since the last call.
    pub fn did(&self) -> Vec<Did> {
        std::mem::take(&mut *lock(&self.0.did))
    }

    /// A stream begins with a picture, and a window that comes to the front is drawn anew.
    fn redraw(&self) {
        let inner = self.0.clone();
        self.0.runtime.spawn(async move {
            tokio::time::sleep(Duration::from_millis(30)).await;
            inner.damaged.notify_one();
        });
    }

    /// The application answers with something that moves for a moment.
    fn react(&self, area: [f64; 4]) {
        let inner = self.0.clone();
        let asked_at = monotonic_ms();
        self.0.runtime.spawn(async move {
            const FRAMES: u32 = 9;
            tokio::time::sleep(REACTION).await;
            for frame in 1..=FRAMES {
                {
                    let [x, y, width, height] = area;
                    let mut canvas = lock(&inner.canvas);
                    canvas.fill([x, y, width, height * f64::from(frame) / f64::from(FRAMES)], 250);
                }
                inner.damaged.notify_one();
                if frame < FRAMES {
                    tokio::time::sleep(ANIMATION / (FRAMES - 1)).await;
                }
            }
            delays::note(asked_at, monotonic_ms());
        });
    }
}

impl Default for Desk {
    fn default() -> Self {
        Self::new()
    }
}

fn share(place: Rect2D) -> [f64; 4] {
    let (width, height) = (f64::from(SIZE.0), f64::from(SIZE.1));
    [place.x / width, place.y / height, place.width / width, place.height / height]
}

/// Sends a picture after each change, and the last change is never lost.
async fn show(desk: std::sync::Weak<Inner>) {
    let interval = Duration::from_secs(1) / PICTURES_PER_SECOND;
    loop {
        let Some(inner) = desk.upgrade() else { return };
        // Looks now and then whether the desktop is still there.
        let damaged = tokio::time::timeout(Duration::from_millis(500), inner.damaged.notified()).await;
        if damaged.is_err() {
            continue;
        }
        let taken_at = monotonic_ms();
        let shown = tokio::task::spawn_blocking({
            let inner = inner.clone();
            move || Picture::new(lock(&inner.canvas).raw(), taken_at)
        });
        if let Ok(Some(picture)) = shown.await {
            inner.pictures.send_replace(Some(Arc::new(picture)));
        }
        drop(inner);
        let spent = Duration::from_secs_f64((monotonic_ms() - taken_at) / 1_000.0);
        tokio::time::sleep(interval.saturating_sub(spent)).await;
    }
}

#[async_trait]
impl Gate for Desk {
    async fn open(&self) -> Result<Access, SharingError> {
        self.redraw();
        Ok(Access {
            user_input: None,
            windows: Arc::new(self.clone()),
            pointer: self.0.pointer.subscribe(),
            input: Arc::new(self.clone()),
            screen: Arc::new(self.clone()),
            inspector: Arc::new(self.clone()),
            programs: Arc::new(self.clone()),
            grant: Box::new(self.clone()),
        })
    }
}

#[async_trait]
impl Grant for Desk {
    async fn ended(&self) {
        std::future::pending().await
    }

    async fn close(&self) {}
}

impl Screen for Desk {
    fn pictures(&self, _: Rect2D) -> Option<Pictures> {
        Some(self.0.pictures.subscribe())
    }
}

#[async_trait]
impl Inspector for Desk {
    async fn password_has_focus(&self) -> bool {
        delays::take(PASSWORD_CHECK).await;
        false
    }

    async fn outline(&self, _: &Window, picture: ImageMapping<'_>) -> Outline {
        delays::take(OUTLINE).await;
        let button =
            |name: &str| Control { role: "push button".into(), label: name.into(), place: Some(tool(name)), is_reachable: true };
        let controls = Controls { window: WINDOW, named: TOOLS.map(button).into() };
        Outline { text: outline(picture), controls: Some(controls) }
    }
}

/// What the window's controls look like to the model.
pub fn outline(picture: ImageMapping<'_>) -> String {
    let element =
        |role: &str, label: String, place: Rect2D| Element { role: role.into(), label, place: Some(place), ..Element::default() };
    let tools = TOOLS.iter().map(|name| element("push button", (*name).into(), tool(name)));
    let chapter = |number: u8| {
        let place = Rect2D::new(100.0, 130.0 + f64::from(number) * 44.0, 330.0, 40.0);
        element("list item", format!("Chapter {number}"), place)
    };
    let inside: Vec<_> = tools.chain((1..=18).map(chapter)).collect();
    let mut elements = vec![element("frame", "Draft".into(), WINDOW)];
    elements[0].children = (1..=inside.len()).collect();
    elements.extend(inside);
    accessibility::outline(&elements, picture)
}

#[async_trait]
impl Windows for Desk {
    fn desktop(&self) -> watch::Receiver<Desktop> {
        self.0.desktop.subscribe()
    }

    async fn activate(&self, window: &Window) {
        self.0.desktop.send_modify(|desktop| desktop.front = Some(window.id.clone()));
        self.redraw();
    }
}

impl Input for Desk {
    fn move_to(&self, to: Point2D) -> Result<(), InputError> {
        *lock(&self.0.place) = to;
        let inner = self.0.clone();
        self.0.runtime.spawn(async move {
            tokio::time::sleep(POINTER_REPORT).await;
            inner.pointer.send_replace(Some(*lock(&inner.place)));
        });
        Ok(())
    }

    fn button(&self, _: u32, pressed: bool) -> Result<(), InputError> {
        if pressed {
            lock(&self.0.did).push(Did::Click(*lock(&self.0.place)));
        } else {
            self.react([0.55, 0.12, 0.3, 0.3]);
        }
        Ok(())
    }

    fn scroll(&self, _: f64, y: f64) -> Result<(), InputError> {
        lock(&self.0.did).push(Did::Scroll(y));
        self.react([0.25, 0.14, 0.4, 0.5]);
        Ok(())
    }

    fn key(&self, _: u32, pressed: bool) -> Result<(), InputError> {
        if pressed {
            lock(&self.0.did).push(Did::Key);
        } else {
            self.react([0.25, 0.14, 0.4, 0.5]);
        }
        Ok(())
    }

    fn keys(&self, chord: &KeyChord) -> Option<Vec<u32>> {
        Some((0..=chord.modifiers.len() as u32).map(|key| key + 1).collect())
    }

    fn text_use(&self) -> TextUse {
        TextUse::Always
    }

    fn text(&self, _: &str) -> Result<(), InputError> {
        lock(&self.0.did).push(Did::Key);
        Ok(())
    }
}

#[async_trait]
impl Programs for Desk {
    async fn find(&self, name: &str) -> Option<Application> {
        (name == "KWrite").then(editor)
    }

    async fn owner(&self, _: &str) -> Option<Application> {
        Some(editor())
    }

    async fn start(&self, _: &Application) -> Result<(), StartError> {
        Ok(())
    }

    async fn open_url(&self, _: &str) -> Result<(), StartError> {
        Ok(())
    }

    async fn notify(&self, _: &str, _: &str) -> Result<(), StartError> {
        Ok(())
    }

    fn desktop(&self) -> Option<String> {
        Some("KDE".into())
    }
}

fn editor() -> Application {
    Application { id: "org.kde.kwrite".into(), names: vec!["KWrite".into()], command: vec!["kwrite".into()], window_class: None }
}
