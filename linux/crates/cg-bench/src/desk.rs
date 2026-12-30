//! A desktop with one window. It answers like KWin: pictures come when something changes and no
//! faster than asked for, and the pointer is reported a moment after it moved.

use crate::delays::{
    self, ANIMATION, OUTLINE, PASSWORD_CHECK, PLAYER, POINTER_REPORT, REACTION, SELECTED, SELECTION_CHECK, SET_TEXT, VOLUME,
    WINDOW_CHANGE,
};
use crate::picture::Canvas;
use crate::scene::{Cause, Did, Part, Scene, WINDOW};
use ab_glyph::FontVec;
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
    /// With it everything on the screen can be read, for a model that gets nothing but the picture.
    font: Option<FontVec>,
    /// Held from the look at the scene until it is drawn, so that no older one is drawn over it.
    painting: Mutex<()>,
    pictures: watch::Sender<Option<Arc<Picture>>>,
    damaged: Notify,
    scene: Mutex<Scene>,
    /// What was typed into each part.
    typed: Mutex<Vec<(&'static str, String)>>,
    /// The next text replaces all that is in the field.
    is_selected: Mutex<bool>,
    /// The parts that were clicked, by what was there at that moment.
    clicked: Mutex<Vec<&'static str>>,
    /// The chords that `keys` was asked for. The code of each is its place here, plus one.
    chords: Mutex<Vec<String>>,
    did: Mutex<Vec<Did>>,
    last_input_at: Mutex<Option<f64>>,
    /// When all of a field was selected, until something is typed over it.
    selected_at: Mutex<Option<f64>>,
    /// How long each of those texts came after that.
    typed_over_after: Mutex<Vec<f64>>,
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Desk {
    /// Must be called within a Tokio runtime.
    pub fn new(scene: Scene) -> Self {
        Self::with(scene, None)
    }

    /// One on which everything is written that a person would read there.
    pub fn readable(scene: Scene, font: FontVec) -> Self {
        Self::with(scene, Some(font))
    }

    fn with(scene: Scene, font: Option<FontVec>) -> Self {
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
            font,
            painting: Mutex::default(),
            pictures: watch::Sender::new(None),
            damaged: Notify::new(),
            scene: Mutex::new(scene),
            typed: Mutex::default(),
            is_selected: Mutex::default(),
            clicked: Mutex::default(),
            chords: Mutex::default(),
            did: Mutex::default(),
            last_input_at: Mutex::default(),
            selected_at: Mutex::default(),
            typed_over_after: Mutex::default(),
        }));
        desk.0.repaint();
        desk.0.damaged.notify_one();
        tokio::spawn(show(Arc::downgrade(&desk.0)));
        desk
    }

    /// What was done since the last call.
    pub fn did(&self) -> Vec<Did> {
        std::mem::take(&mut *lock(&self.0.did))
    }

    /// The parts that were clicked, in order.
    pub fn clicked(&self) -> Vec<&'static str> {
        lock(&self.0.clicked).clone()
    }

    /// The screen as the model gets it.
    pub fn jpeg(&self) -> Vec<u8> {
        Picture::new(lock(&self.0.canvas).raw(), monotonic_ms()).expect("a full picture").jpeg()
    }

    /// The window as it is now.
    pub fn scene(&self) -> Scene {
        lock(&self.0.scene).clone()
    }

    /// All that is in a field, with what was there before.
    pub fn text_in(&self, name: &str) -> String {
        content(lock(&self.0.scene).part(name), &lock(&self.0.typed))
    }

    /// When the last input came, on [`monotonic_ms`].
    pub fn last_input_at(&self) -> Option<f64> {
        *lock(&self.0.last_input_at)
    }

    /// The times from the end of each "select all" to the first letter over it.
    pub fn typed_over_after(&self) -> Vec<f64> {
        lock(&self.0.typed_over_after).clone()
    }

    fn note(&self, new: Did) {
        *lock(&self.0.last_input_at) = Some(monotonic_ms());
        lock(&self.0.did).push(new);
    }

    /// Letters that follow each other into the same part are one text.
    fn note_text(&self, text: &str) {
        let into = lock(&self.0.scene).focused;
        if let Some(selected_at) = lock(&self.0.selected_at).take() {
            lock(&self.0.typed_over_after).push(monotonic_ms() - selected_at);
        }
        *lock(&self.0.last_input_at) = Some(monotonic_ms());
        if let Some(part) = into {
            if std::mem::take(&mut *lock(&self.0.is_selected)) {
                self.empty(part);
            }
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

    fn empty(&self, field: &str) {
        lock(&self.0.scene).parts.iter_mut().filter(|part| part.name == field).for_each(|part| part.value = "");
        lock(&self.0.typed).retain(|(name, _)| *name != field);
    }

    /// What every field does with these keys.
    fn edit(&self, chord: &str) {
        let Some(field) = lock(&self.0.scene).focused else { return };
        match chord {
            "ctrl+a" => *lock(&self.0.is_selected) = true,
            "backspace" | "delete" if std::mem::take(&mut *lock(&self.0.is_selected)) => self.empty(field),
            "backspace" => {
                if let Some((_, text)) = lock(&self.0.typed).iter_mut().find(|(name, _)| *name == field) {
                    text.pop();
                }
            }
            "tab" => {
                *lock(&self.0.is_selected) = false;
                let mut scene = lock(&self.0.scene);
                let fields: Vec<_> =
                    scene.parts.iter().filter(|part| part.is_shown && part.takes_text()).map(|part| part.name).collect();
                let at = fields.iter().position(|name| *name == field).map_or(0, |at| (at + 1) % fields.len());
                scene.focused = fields.get(at).copied();
            }
            _ => return,
        }
        self.react([0.0; 4], REACTION);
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
                let later = lock(&inner.scene).effects.iter().find_map(|effect| match (effect.on, cause) {
                    (Cause::Later(name, after), Cause::Click(clicked)) if name == clicked => Some((effect.on, after)),
                    _ => None,
                });
                if let Some((cause, after)) = later {
                    tokio::time::sleep(after).await;
                    inner.change(cause);
                }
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
            if inner.font.is_some() {
                inner.repaint();
                return inner.damaged.notify_one();
            }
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
    /// Draws all of the window anew, if it can be read.
    fn repaint(&self) {
        let Some(font) = &self.font else { return };
        let _painting = lock(&self.painting);
        let (scene, typed) = (lock(&self.scene).clone(), lock(&self.typed).clone());
        let mut canvas = Canvas::window(SIZE.0, SIZE.1);
        let front = self.desktop.borrow().front().map(|window| {
            format!("{} – {}", window.title, if window.app_id == scene.app_id { scene.app } else { &window.app_id })
        });
        canvas.fill(share(Rect2D::new(96.0, 14.0, 1728.0, 40.0)), 225);
        canvas.letter(font, &front.unwrap_or_default(), Rect2D::new(110.0, 16.0, 1200.0, 34.0), 26.0);
        for part in scene.parts.iter().filter(|part| part.is_shown) {
            let has_focus = scene.focused == Some(part.name);
            let is_chosen = scene.chosen == Some(part.name);
            write(&mut canvas, font, part, &content(part, &typed), has_focus, is_chosen);
        }
        *lock(&self.canvas) = canvas;
    }

    fn change(&self, cause: Cause) {
        let mut scene = lock(&self.scene);
        if let Cause::Click(name) = cause {
            if scene.part(name).takes_text() {
                scene.focused = Some(name);
            } else if scene.part(name).role == "list item" {
                scene.chosen = Some(name);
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
            if let Some(field) = effect.empties {
                lock(&self.typed).retain(|(name, _)| *name != field);
            }
        }
        drop(scene);
        self.repaint();
        self.damaged.notify_one();
    }

    /// The part on top at a point. What a dialog holds comes after the dialog.
    fn at(&self, point: Point2D) -> Option<&'static str> {
        let scene = lock(&self.scene);
        scene.parts.iter().rfind(|part| part.is_shown && part.place.contains(point)).map(|part| part.name)
    }
}

/// What a field holds, or the state of anything else.
fn content(part: &Part, typed: &[(&'static str, String)]) -> String {
    let written = typed.iter().find(|(name, _)| *name == part.name).map(|(_, text)| text.as_str()).unwrap_or_default();
    format!("{}{written}", part.value)
}

/// Draws a part with its name and what it holds, like an ordinary application.
fn write(canvas: &mut Canvas, font: &FontVec, part: &Part, content: &str, has_focus: bool, is_chosen: bool) {
    const SIZE: f32 = 24.0;
    let Rect2D { x, y, width, height } = part.place;
    let edge = if has_focus { 3.0 } else { 1.0 };
    let is_on = is_chosen || content == "on";
    canvas.fill(share(part.place), if has_focus || is_on { 30 } else { 140 });
    let inner = Rect2D::new(x + edge, y + edge, width - 2.0 * edge, height - 2.0 * edge);
    canvas.fill(
        share(inner),
        if is_on {
            150
        } else if part.takes_text() {
            254
        } else {
            225
        },
    );
    let line = if part.is_tall() { y + 8.0 } else { y + (height - f64::from(SIZE) * 1.3).max(0.0) / 2.0 };
    let place = Rect2D::new(x + 8.0, line, width - 12.0, y + height - line);
    let text = match part.role {
        "password text" => "•".repeat(content.chars().count()),

        _ if part.takes_text() => content.to_owned(),
        "progress bar" => format!("{} ({content})", part.name),
        _ => part.name.to_owned(),
    };
    // An empty field shows what it is for.
    let text = if part.takes_text() && content.is_empty() { format!("[{}]", part.name) } else { text };
    canvas.letter(font, &text, place, SIZE);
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
            Field {
                id: part.name.into(),
                place: Some(part.place),
                text,
                is_selected: *lock(&self.0.is_selected),
                can_be_set: true,
            }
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

    async fn selection(&self) -> Option<(String, bool)> {
        delays::take(SELECTION_CHECK).await;
        let field = lock(&self.0.scene).focused?;
        let is_told = lock(&self.0.selected_at).is_some_and(|at| monotonic_ms() - at >= SELECTED.as_secs_f64() * 1_000.0);
        Some((field.into(), is_told))
    }

    async fn replace_text(&self, field: &str, text: &str, only_over: Option<&str>) -> Option<String> {
        delays::take(SET_TEXT).await;
        let part = lock(&self.0.scene).focused.filter(|part| *part == field)?;
        let old = self.text_in(part);
        if only_over.is_some_and(|expected| expected != old) {
            return None;
        }
        self.empty(part);
        lock(&self.0.typed).push((part, text.into()));
        self.note(Did::Replaced(part, text.into()));
        self.0.repaint();
        self.0.damaged.notify_one();
        Some(old)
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
        elements.push(Element {
            role: part.role.into(),
            label: part.name.into(),
            value: content(part, typed),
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
            *lock(&self.0.is_selected) = false;
            lock(&self.0.clicked).extend(self.0.at(at));
        } else {
            self.answer(self.0.at(at).map(Cause::Click));
        }
        Ok(())
    }

    fn scroll(&self, _: f64, y: f64) -> Result<(), InputError> {
        self.note(Did::Scroll(y));
        lock(&self.0.scene).scroll(y);
        self.react([0.25, 0.14, 0.4, 0.5], REACTION);
        Ok(())
    }

    fn key(&self, key: u32, pressed: bool) -> Result<(), InputError> {
        let chord = lock(&self.0.chords)[key as usize - 1].clone();
        if pressed {
            self.edit(&chord);
            self.note(Did::Key(chord));
        } else {
            *lock(&self.0.selected_at) = (chord == "ctrl+a").then(monotonic_ms);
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
        self.0.repaint();
        self.0.damaged.notify_one();
        Ok(())
    }
}

#[async_trait]
impl Programs for Desk {
    async fn find(&self, name: &str) -> Option<Application> {
        let scene = lock(&self.0.scene);
        let known = scene.installed.iter().chain([&scene.app]).find(|known| known.eq_ignore_ascii_case(name))?;
        let id = if *known == scene.app { scene.app_id } else { known };
        Some(Application { id: id.into(), names: vec![(*known).into()], command: Vec::new(), window_class: None })
    }

    async fn installed(&self, name: &str) -> Installed {
        self.find(name).await.map_or(Installed::None, |app| Installed::One(app.name().to_owned()))
    }

    async fn owner(&self, _: &str) -> Option<Application> {
        Some(self.application())
    }

    async fn start(&self, app: &Application) -> Result<(), StartError> {
        self.note(Did::Open(app.id.clone()));
        let started = lock(&self.0.scene).installed.iter().find(|name| **name == app.id).copied();
        if let Some(name) = started {
            self.0.desktop.send_modify(|desktop| {
                let window = Window { id: name.into(), app_id: name.into(), title: name.into(), ..desktop.windows[0].clone() };
                desktop.front = Some(window.id.clone());
                desktop.windows.push(window);
            });
            self.answer(Some(Cause::Open(name)));
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Clicks, and waits until the window shows what that does.
    async fn click(desk: &Desk, name: &str, is_shown: impl Fn(&Scene) -> bool) {
        desk.move_to(desk.scene().part(name).place.center()).unwrap();
        desk.button(0, true).unwrap();
        desk.button(0, false).unwrap();
        let change = async {
            while !is_shown(&desk.scene()) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(10), change).await.expect("the click does nothing");
    }

    #[tokio::test]
    async fn the_window_does_what_a_click_asks_for() {
        let desk = Desk::new(Scene::trash());
        click(&desk, "old-notes.txt", |scene| scene.chosen == Some("old-notes.txt")).await;
        click(&desk, "Move to Trash", |scene| !scene.part("old-notes.txt").is_shown).await;
        assert_eq!(desk.clicked(), ["old-notes.txt", "Move to Trash"]);
    }

    #[tokio::test]
    async fn a_selected_text_is_replaced() {
        let desk = Desk::new(Scene::files());
        click(&desk, "Location", |scene| scene.focused == Some("Location")).await;
        desk.edit("ctrl+a");
        desk.text("/tmp").unwrap();
        assert_eq!(desk.text_in("Location"), "/tmp");
        desk.edit("backspace");
        assert_eq!(desk.text_in("Location"), "/tm");
    }

    #[tokio::test]
    async fn a_list_scrolls_as_far_as_it_goes() {
        let desk = Desk::new(Scene::chapters());
        Input::scroll(&desk, 0.0, 1e6).unwrap();
        let (list, scene) = (desk.scene().part("Chapters").place, desk.scene());
        assert!(scene.part("Chapter 60").is_shown && !scene.part("Chapter 1").is_shown);
        assert_eq!(scene.part("Chapter 60").place.max_y(), list.max_y());
        Input::scroll(&desk, 0.0, -1e6).unwrap();
        assert!(desk.scene().part("Chapter 1").is_shown);
    }
}
