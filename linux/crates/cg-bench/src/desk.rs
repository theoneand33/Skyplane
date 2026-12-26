//! A desktop with one window. It answers like KWin: pictures come when something changes and no
//! faster than asked for, and the pointer is reported a moment after it moved.

use crate::delays::{self, ANIMATION, OUTLINE, PASSWORD_CHECK, PLAYER, POINTER_REPORT, REACTION, VOLUME, WINDOW_CHANGE};
use crate::picture::Canvas;
use crate::scene::{Cause, Did, Part, Scene, WINDOW};
use async_trait::async_trait;
use cg_core::clock::monotonic_ms;
use cg_core::controls::Controls;
use cg_core::coordinates::ImageMapping;
use cg_core::desktop_control::{MediaControl, WindowChange};
use cg_core::key_chord::KeyChord;
use cg_core::models::{Field, Point2D, Rect2D};
use cg_core::ports::{Installed, SharingError};
use cg_desktop::accessibility::{self, Element};
use cg_desktop::accessibility::{Inspector, Outline};
use cg_desktop::apps::{Application, Programs, StartError};
use cg_desktop::capture::{PICTURES_PER_SECOND, Picture, Pictures, Screen};
use cg_desktop::input::{Input, InputError, TextUse};
use cg_desktop::media::{Media, MediaError};
use cg_desktop::paused::PausedApps;
use cg_desktop::session::{Access, Gate, Grant};
use cg_desktop::windows::{Desktop, PointerPosition, Screen as Monitor, Window, Windows};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::runtime::Handle;
use tokio::sync::{Notify, watch};

const SIZE: (u32, u32) = (1920, 1080);

#[derive(Clone)]
pub struct Desk(Arc<Inner>);

struct Inner {
    runtime: Handle,
    desktop: watch::Sender<Desktop>,
    pointer: watch::Sender<Option<PointerPosition>>,
    /// Where the pointer is, before anyone is told.
    place: Mutex<Point2D>,
    canvas: Mutex<Canvas>,
    pictures: watch::Sender<Option<Arc<Picture>>>,
    damaged: Notify,
    scene: Mutex<Scene>,
    /// What was typed into each part.
    typed: Mutex<Vec<(&'static str, String)>>,
    /// The chords that `keys` was asked for. The code of each is its place here, plus one.
    chords: Mutex<Vec<String>>,
    did: Mutex<Vec<Did>>,
    last_input_at: Mutex<Option<f64>>,
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Desk {
    /// Must be called within a Tokio runtime.
    pub fn new(scene: Scene) -> Self {
        let bounds = Rect2D::new(0.0, 0.0, f64::from(SIZE.0), f64::from(SIZE.1));
        let content = Some(WINDOW);
        let (app_id, title) = (scene.app_id.into(), scene.title.into());
        let window = Window { id: "editor".into(), app_id, title, pid: Some(1), content, ..Window::default() };
        let desktop = Desktop {
            screens: vec![Monitor { bounds, scale: 1.0, name: None }],
            windows: vec![window],
            front: Some("editor".into()),
            ..Desktop::default()
        };
        let start = Point2D::new(960.0, 700.0);
        let mut canvas = Canvas::window(SIZE.0, SIZE.1);
        for part in scene.parts.iter().filter(|part| part.is_shown) {
            draw(&mut canvas, part);
        }
        let desk = Self(Arc::new(Inner {
            runtime: Handle::current(),
            desktop: watch::Sender::new(desktop),
            pointer: watch::Sender::new(Some(start.into())),
            place: Mutex::new(start),
            canvas: Mutex::new(canvas),
            pictures: watch::Sender::new(None),
            damaged: Notify::new(),
            scene: Mutex::new(scene),
            typed: Mutex::default(),
            chords: Mutex::default(),
            did: Mutex::default(),
            last_input_at: Mutex::default(),
        }));
        desk.0.damaged.notify_one();
        tokio::spawn(show(Arc::downgrade(&desk.0)));
        desk
    }

    /// What was done since the last call.
    pub fn did(&self) -> Vec<Did> {
        std::mem::take(&mut *lock(&self.0.did))
    }

    /// When the last input came, on [`monotonic_ms`].
    pub fn last_input_at(&self) -> Option<f64> {
        *lock(&self.0.last_input_at)
    }

    fn note(&self, new: Did) {
        *lock(&self.0.last_input_at) = Some(monotonic_ms());
        lock(&self.0.did).push(new);
    }

    /// Letters that follow each other into the same part are one text.
    fn note_text(&self, text: &str) {
        let into = lock(&self.0.scene).focused;
        *lock(&self.0.last_input_at) = Some(monotonic_ms());
        if let Some(part) = into {
            let mut typed = lock(&self.0.typed);
            match typed.iter_mut().find(|(name, _)| *name == part) {
                Some((_, before)) => before.push_str(text),
                None => typed.push((part, text.into())),
            }
        }
        let mut did = lock(&self.0.did);
        match did.last_mut() {
            Some(Did::Text(before, letters)) if *before == into => letters.push_str(text),
            _ => did.push(Did::Text(into, text.into())),
        }
    }

    /// The application does what the input asks for, after the time it needs.
    fn answer(&self, cause: Option<Cause>) {
        let (reaction, area) = {
            let scene = lock(&self.0.scene);
            // A field shows its cursor, a button does something in the window.
            let field = match cause {
                Some(Cause::Click(name)) => Some(scene.part(name)).filter(|part| part.takes_text()),
                _ => None,
            };
            (scene.reaction, field.map_or([0.55, 0.12, 0.3, 0.3], |field| share(field.place)))
        };
        if let Some(cause) = cause {
            let inner = self.0.clone();
            self.0.runtime.spawn(async move {
                tokio::time::sleep(reaction).await;
                inner.change(cause);
            });
        }
        self.react(area, reaction);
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
    fn react(&self, area: [f64; 4], reaction: Duration) {
        let inner = self.0.clone();
        let asked_at = monotonic_ms();
        self.0.runtime.spawn(async move {
            const FRAMES: u32 = 9;
            tokio::time::sleep(reaction).await;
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

impl Inner {
    fn change(&self, cause: Cause) {
        let mut scene = lock(&self.scene);
        if let Cause::Click(name) = cause {
            if scene.part(name).takes_text() {
                scene.focused = Some(name);
            }
            scene.parts.iter_mut().filter(|part| part.name == name).for_each(Part::toggle);
        }
        let effects: Vec<_> = scene.effects.iter().filter(|effect| effect.on == cause).copied().collect();
        for effect in effects {
            for name in effect.shows {
                let index = scene.parts.iter().position(|part| part.name == *name).expect("a part of the window");
                scene.parts[index].is_shown = true;
                draw(&mut lock(&self.canvas), &scene.parts[index]);
            }
            for name in effect.hides {
                let index = scene.parts.iter().position(|part| part.name == *name).expect("a part of the window");
                scene.parts[index].is_shown = false;
                let place = scene.parts[index].place;
                let mut canvas = lock(&self.canvas);
                canvas.fill(share(place), 235);
                for behind in scene.parts.iter().filter(|part| part.is_shown && part.place.overlaps(place)) {
                    draw(&mut canvas, behind);
                }
            }
            scene.focused = effect.focuses.or(scene.focused);
        }
        drop(scene);
        self.damaged.notify_one();
    }

    /// The part on top at a point. What a dialog holds comes after the dialog.
    fn at(&self, point: Point2D) -> Option<&'static str> {
        let scene = lock(&self.scene);
        scene.parts.iter().rfind(|part| part.is_shown && part.place.contains(point)).map(|part| part.name)
    }
}

/// Text is only where a part has it. Anywhere else nothing would describe it.
fn draw(canvas: &mut Canvas, part: &Part) {
    canvas.fill(share(part.place), shade(part));
    if matches!(part.role, "text" | "document web") {
        // Within the borders, also at the end of the last line.
        let Rect2D { x, y, width, height } = part.place;
        canvas.write(share(Rect2D::new(x + 20.0, y + 10.0, width - 40.0, height - 40.0)));
    }
}

fn shade(part: &Part) -> u8 {
    if part.role == "dialog" {
        245
    } else if part.takes_text() {
        254
    } else {
        160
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
            media: Some(Arc::new(self.clone())),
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
        let scene = lock(&self.0.scene);
        scene.focused.is_some_and(|name| scene.part(name).role == "password text")
    }

    async fn outline(&self, _: &Window, picture: ImageMapping<'_>) -> Outline {
        delays::take(OUTLINE).await;
        let scene = lock(&self.0.scene);
        let elements = elements(&scene, &lock(&self.0.typed));
        let focused = scene.focused.map(|name| scene.part(name));
        let field = focused.filter(|part| part.takes_text() && part.role != "password text");
        let field = field.map(|part| {
            let text = elements.iter().find(|element| element.label == part.name).map(|element| element.value.clone());
            Field { id: part.name.into(), place: Some(part.place), text }
        });
        let controls = Controls {
            window: WINDOW,
            named: accessibility::named(&elements),
            unread: 0,
            page: None,
            scroll_areas: Vec::new(),
            shows_web: accessibility::shows_web(&elements),
        };
        let (popups, lists) = (accessibility::popups(&elements), accessibility::lists(&elements));
        let told = accessibility::told(&elements, WINDOW);
        Outline { text: accessibility::outline(&elements, picture), told, controls: Some(controls), popups, lists, field }
    }
}

/// What the window's controls look like to the model before anything happened.
pub fn outline(scene: &Scene, picture: ImageMapping<'_>) -> String {
    accessibility::outline(&elements(scene, &[]), picture)
}

fn elements(scene: &Scene, typed: &[(&'static str, String)]) -> Vec<Element> {
    let window = Element { role: "frame".into(), label: scene.title.into(), place: Some(WINDOW), ..Element::default() };
    let mut elements = vec![window];
    let shown: Vec<&Part> = scene.parts.iter().filter(|part| part.is_shown).collect();
    for (index, part) in shown.iter().enumerate() {
        let written = typed.iter().find(|(name, _)| *name == part.name).map(|(_, text)| text.as_str()).unwrap_or_default();
        elements.push(Element {
            role: part.role.into(),
            label: part.name.into(),
            value: format!("{}{written}", part.value),
            place: Some(part.place),
            has_focus: scene.focused == Some(part.name),
            ..Element::default()
        });
        let parent = part.within.and_then(|within| shown.iter().position(|part| part.name == within)).map_or(0, |at| at + 1);
        elements[parent].children.push(index + 1);
    }
    elements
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

    fn can(&self, change: WindowChange) -> bool {
        change == WindowChange::Maximize
    }

    async fn change(&self, _: &Window, _: WindowChange) {
        self.note(Did::Control("Maximize"));
        self.answer(None);
        let inner = self.0.clone();
        self.0.runtime.spawn(async move {
            delays::take(WINDOW_CHANGE).await;
            let everything = Rect2D::new(0.0, 0.0, f64::from(SIZE.0), f64::from(SIZE.1));
            inner.desktop.send_modify(|desktop| desktop.windows[0].content = Some(everything));
        });
    }
}

/// The button that does the same, and how long it takes to ask for it without the button.
fn button(control: MediaControl) -> Option<(&'static str, Duration)> {
    match control {
        MediaControl::Pause => Some(("Pause", PLAYER)),
        MediaControl::VolumeUp => Some(("Volume up", VOLUME)),
        _ => None,
    }
}

#[async_trait]
impl Media for Desk {
    async fn can(&self, control: MediaControl, _: &PausedApps) -> bool {
        let Some((name, delay)) = button(control) else { return false };
        delays::take(delay).await;
        lock(&self.0.scene).parts.iter().any(|part| part.name == name)
    }

    async fn control(&self, control: MediaControl, _: &PausedApps) -> Result<String, MediaError> {
        let (name, delay) = button(control).ok_or_else(|| MediaError::Unchanged("Nothing here does that".into()))?;
        delays::take(delay).await;
        self.note(Did::Control(name));
        self.answer(None);
        Ok(name.into())
    }
}

impl Input for Desk {
    fn move_to(&self, to: Point2D) -> Result<(), InputError> {
        *lock(&self.0.place) = to;
        let inner = self.0.clone();
        self.0.runtime.spawn(async move {
            tokio::time::sleep(POINTER_REPORT).await;
            inner.pointer.send_replace(Some((*lock(&inner.place)).into()));
        });
        Ok(())
    }

    fn button(&self, _: u32, pressed: bool) -> Result<(), InputError> {
        let at = *lock(&self.0.place);
        if pressed {
            self.note(Did::Click(at));
        } else {
            self.answer(self.0.at(at).map(Cause::Click));
        }
        Ok(())
    }

    fn scroll(&self, _: f64, y: f64) -> Result<(), InputError> {
        self.note(Did::Scroll(y));
        self.react([0.25, 0.14, 0.4, 0.5], REACTION);
        Ok(())
    }

    fn key(&self, key: u32, pressed: bool) -> Result<(), InputError> {
        let chord = lock(&self.0.chords)[key as usize - 1].clone();
        if pressed {
            self.note(Did::Key(chord));
        } else {
            let effects = lock(&self.0.scene).effects.clone();
            let does = effects.iter().map(|effect| effect.on).find(|on| matches!(on, Cause::Key(key) if *key == chord));
            self.answer(does);
        }
        Ok(())
    }

    /// One key for each chord.
    fn keys(&self, chord: &KeyChord) -> Option<Vec<u32>> {
        let modifiers = chord.modifiers.iter().map(|modifier| format!("{modifier:?}+").to_lowercase());
        let name = modifiers.collect::<String>() + &chord.key;
        let mut chords = lock(&self.0.chords);
        let index = chords.iter().position(|known| *known == name).unwrap_or_else(|| {
            chords.push(name);
            chords.len() - 1
        });
        Some(vec![index as u32 + 1])
    }

    fn text_use(&self, _: char) -> TextUse {
        TextUse::Always
    }

    fn text(&self, text: &str) -> Result<(), InputError> {
        self.note_text(text);
        self.0.damaged.notify_one();
        Ok(())
    }
}

#[async_trait]
impl Programs for Desk {
    async fn find(&self, name: &str) -> Option<Application> {
        (name == lock(&self.0.scene).app).then(|| self.application())
    }

    async fn installed(&self, name: &str) -> Installed {
        self.find(name).await.map_or(Installed::None, |app| Installed::One(app.name().to_owned()))
    }

    async fn owner(&self, _: &str) -> Option<Application> {
        Some(self.application())
    }

    async fn start(&self, app: &Application) -> Result<(), StartError> {
        self.note(Did::Open(app.id.clone()));
        Ok(())
    }

    async fn open_url(&self, url: &str) -> Result<(), StartError> {
        self.note(Did::Open(url.into()));
        Ok(())
    }

    async fn browser(&self) -> Option<Application> {
        None
    }

    async fn notify(&self, _: &str, _: &str) -> Result<(), StartError> {
        Ok(())
    }

    fn desktop(&self) -> Option<String> {
        Some("KDE".into())
    }
}

impl Desk {
    fn application(&self) -> Application {
        let scene = lock(&self.0.scene);
        Application { id: scene.app_id.into(), names: vec![scene.app.into()], command: Vec::new(), window_class: None }
    }
}
