//! Takes the frames the model decides on: the screen under the pointer, with what is in front.

#[cfg(target_os = "windows")]
mod graphics_capture;
mod picture;
#[cfg(target_os = "linux")]
mod pipewire;
#[cfg(target_os = "macos")]
mod screen_capture_kit;

#[cfg(target_os = "windows")]
pub use graphics_capture::GraphicsCapture;
pub use picture::{Picture, PixelOrder, RawPicture};
#[cfg(target_os = "linux")]
pub use pipewire::{PipeWire, SharedScreen};
#[cfg(target_os = "macos")]
pub use screen_capture_kit::ScreenCaptureKit;

use crate::apps::Programs;
use crate::paused::PausedApps;
use crate::windows::{Desktop, Pointer, Window, Windows, still_reports};
use async_trait::async_trait;
use cg_core::clock::monotonic_ms;
use cg_core::controls::Controls;
use cg_core::coordinates::ImageMapping;
use cg_core::models::{DisplayDescriptor, Field, Ground, Point2D, Rect2D, ScreenFrame};
use cg_core::ports::{CaptureError, ScreenCapture};
use cg_core::safety::apps::{AppClass, classify};
use cg_core::trace::{self, Stage};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::time::timeout;

/// The most pictures a second that are asked for. A still screen sends none.
pub const PICTURES_PER_SECOND: u32 = 30;
/// A frame younger than this is served again if nothing has changed.
const REUSE_MS: f64 = 250.0;
/// Pictures come only when something on the screen changes. When none comes in the time between two of
/// them, and a little for its way here, the last one still shows the screen.
pub(crate) const NEXT_PICTURE: Duration = Duration::from_millis(1_000 / PICTURES_PER_SECOND as u64 + 17);
/// How long to wait for a picture without what was private on the screen.
const CLEAN_PICTURE: Duration = Duration::from_secs(1);
/// How long a desktop may go on drawing a window that it no longer reports, to let it fade or shrink.
const FAREWELL: Duration = Duration::from_millis(500);
const FIRST_PICTURE: Duration = Duration::from_secs(3);
/// How often to try again when another window comes to the front meanwhile.
const TRIES: usize = 3;

pub type Pictures = watch::Receiver<Option<Arc<Picture>>>;

/// Pictures of the screens.
pub trait Screen: Send + Sync {
    /// The pictures of the screen with these bounds, as they come. `None` if it is not shared with
    /// Skyplane. A closed channel means that sharing has ended.
    fn pictures(&self, bounds: Rect2D) -> Option<Pictures>;
}

/// What accessibility data tells about the front window.
#[async_trait]
pub trait Inspector: Send + Sync {
    /// Whether the user's keys go into a password field now.
    async fn password_has_focus(&self) -> bool;
    /// `picture` is what the model gets to see with it.
    async fn outline(&self, window: &Window, picture: ImageMapping<'_>) -> Outline;
}

/// What a window consists of.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Outline {
    /// The controls, one per line, with their place in the picture.
    pub text: String,
    /// The places of what it tells about, in global screen points. `None` if it is not complete.
    pub told: Option<Vec<Rect2D>>,
    /// `None` if they may be those of another window.
    pub controls: Option<Controls>,
    /// Open dialogs and menus, as far as they could be read.
    pub popups: usize,
    pub lists: usize,
    /// The text field that has the keyboard. `None` if that is not certain.
    pub field: Option<Field>,
}

pub struct Capture {
    screen: Arc<dyn Screen>,
    inspector: Arc<dyn Inspector>,
    programs: Arc<dyn Programs>,
    pub(crate) windows: Arc<dyn Windows>,
    pointer: Pointer,
    paused: PausedApps,
    front: Arc<Mutex<Front>>,
    last: Mutex<Last>,
    follower: JoinHandle<()>,
}

/// Which window is in front and since when, to tell whether a picture can show an earlier one.
#[derive(Default)]
struct Front {
    window: Option<Window>,
    since: f64,
    /// As it was last noticed.
    desktop: Desktop,
    /// Until when each screen showed what no picture may, which an old one would show.
    private_until: Vec<(Rect2D, f64)>,
}

#[derive(Default)]
struct Last {
    sequence: u64,
    frame: Option<(ScreenFrame, Arc<Picture>, Option<Window>)>,
}

impl Capture {
    /// Must be called within a Tokio runtime.
    pub fn new(
        screen: Arc<dyn Screen>,
        windows: Arc<dyn Windows>,
        pointer: Pointer,
        inspector: Arc<dyn Inspector>,
        programs: Arc<dyn Programs>,
        paused: PausedApps,
    ) -> Self {
        let front = Arc::new(Mutex::new(Front::default()));
        let follower = tokio::spawn({
            let (front, mut desktop, mut paused) = (front.clone(), windows.desktop(), paused.clone());
            async move {
                loop {
                    lock(&front).notice(&desktop.borrow_and_update(), &paused);
                    tokio::select! {
                        changed = desktop.changed() => if changed.is_err() { return },
                        () = paused.changed() => {}
                    }
                }
            }
        });
        Self { screen, inspector, programs, windows, pointer, paused, front, last: Mutex::default(), follower }
    }

    async fn frame(&self, fresh: bool) -> Result<ScreenFrame, CaptureError> {
        for _ in 0..TRIES {
            let desktop = self.guarded().await?;
            let display = self.display(&desktop)?;
            self.keep_out_of_paused(&desktop, display.bounds)?;
            let closed =
                || CaptureError("This screen is not shared with Skyplane. Share it in the screen sharing request.".into());
            let mut pictures = self.screen.pictures(display.bounds).ok_or_else(closed)?;
            let asked_at = monotonic_ms();
            let picture = self.current_picture(&mut pictures, display.bounds, if fresh { asked_at } else { 0.0 }).await?;
            trace::mark_since(Stage::ScreenCaptured, asked_at);
            if !fresh && let Some(frame) = self.reusable(&picture, &desktop, &display) {
                return Ok(frame);
            }
            let taken_at = monotonic_ms();
            let encoding = tokio::task::spawn_blocking({
                let picture = picture.clone();
                move || {
                    let encoded = (picture.jpeg(), picture.hash(), picture.shades());
                    trace::mark_since(Stage::PictureEncoded, taken_at);
                    encoded
                }
            });
            let mapping = mapping_of(&display, &picture);
            let summary = async {
                let outline = match desktop.front() {
                    Some(window) => self.inspector.outline(window, mapping).await,
                    None => Outline::default(),
                };
                trace::mark_since(Stage::AccessibilityRead, taken_at);
                outline
            };
            let (encoded, summary, names) = tokio::join!(encoding, summary, self.surroundings(&desktop));
            let (jpeg, hash, shades) = encoded.map_err(|_| CaptureError("The picture could not be encoded.".into()))?;
            let after = self.guarded().await?;
            self.keep_out_of_paused(&after, display.bounds)?;
            // Something private came and went meanwhile.
            if lock(&self.front).private_until(display.bounds).is_some_and(|until| until >= picture.taken_at) {
                continue;
            }
            if !is_same_window(desktop.front(), after.front()) {
                continue;
            }
            let window = after.front().cloned();
            let (app_id, title) = window.as_ref().map(|w| (w.app_id.clone(), w.title.clone())).unwrap_or_default();
            let frontmost_app = match &window {
                Some(window) => self.name(window).await,
                None => "Desktop".into(),
            };
            let controls = summary.controls.filter(|_| !after.front_is_covered());
            let areas =
                controls.as_ref().map(|controls| scroll_areas(controls, mapping_of(&display, &picture))).unwrap_or_default();
            let shown = window.as_ref().and_then(|window| mapping.rect_from_screen(window.content?));
            let is_described = !after.front_is_covered()
                && shown.zip(summary.told).is_some_and(|(shown, told)| {
                    let told: Vec<_> = told.into_iter().filter_map(|place| mapping.rect_from_screen(place)).collect();
                    !picture.shows_more(shown, &told)
                });
            let (popups, lists, field) = (summary.popups, summary.lists, summary.field);
            let ground = window.as_ref().map(|window| Ground { window: window.id.clone(), popups, lists, field });
            let mut last = lock(&self.last);
            last.sequence += 1;
            let frame = ScreenFrame {
                sequence: last.sequence,
                monotonic_ms: taken_at,
                display,
                image_width: picture.width,
                image_height: picture.height,
                jpeg: jpeg.into(),
                perceptual_hash: hash,
                frontmost_app,
                frontmost_app_id: app_id,
                window_title: title,
                // A window on top could get the click that is meant for one of them.
                controls: controls.map(Arc::new),
                ax_summary: [names, areas, summary.text]
                    .iter()
                    .filter(|part| !part.is_empty())
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("\n"),
                is_described,
                ground,
                shades: Some(Arc::new(shades)),
            };
            last.frame = Some((frame.clone(), picture, window));
            return Ok(frame);
        }
        Err(CaptureError("The screen could not be read because the front window kept changing.".into()))
    }

    /// The pictures of one screen, as they come. `None` if it is not shared.
    pub(crate) fn pictures(&self, bounds: Rect2D) -> Option<Pictures> {
        self.screen.pictures(bounds)
    }

    /// Fails if a paused application is in front or on this screen.
    pub(crate) fn keep_out_of_paused(&self, desktop: &Desktop, screen: Rect2D) -> Result<(), CaptureError> {
        self.paused.on_screen(desktop, screen).map_or(Ok(()), |reason| Err(self.blocked(reason)))
    }

    fn blocked(&self, reason: String) -> CaptureError {
        lock(&self.last).frame = None;
        CaptureError(reason)
    }

    /// The desktop, if what is in front does not have to stay private. For the rest of a screen see
    /// [`Self::keep_out_of_paused`].
    pub(crate) async fn guarded(&self) -> Result<Desktop, CaptureError> {
        let reports = self.windows.desktop();
        if !still_reports(&reports) {
            return Err(CaptureError("The desktop no longer reports its windows. Start sharing again.".into()));
        }
        let desktop = reports.borrow().clone();
        lock(&self.front).notice(&desktop, &self.paused);
        let blocked = |reason: &str| Err(self.blocked(format!("Screen capture blocked: {reason}")));
        // Before anything asks the application about its fields.
        if let Some(reason) = self.paused.in_front(&desktop) {
            return Err(self.blocked(reason));
        }
        if desktop.front().is_some_and(holds_secrets) {
            return blocked("a password manager or a system prompt is in front.");
        }
        if self.inspector.password_has_focus().await {
            return blocked("a password field has the keyboard.");
        }
        Ok(desktop)
    }

    fn display(&self, desktop: &Desktop) -> Result<DisplayDescriptor, CaptureError> {
        let pointer = self.pointer.borrow().map_or(Point2D::new(0.0, 0.0), |place| place.at);
        desktop.display_at(pointer).ok_or_else(|| CaptureError("The desktop reports no screen.".into()))
    }

    /// The newest picture of `screen`. If something changes there, one that was taken after `from`.
    pub(crate) async fn current_picture(
        &self,
        pictures: &mut Pictures,
        screen: Rect2D,
        from: f64,
    ) -> Result<Arc<Picture>, CaptureError> {
        let gone_at = lock(&self.front).private_until(screen);
        let left_ms = gone_at.map_or(0.0, |at| at + FAREWELL.as_secs_f64() * 1_000.0 - monotonic_ms());
        if left_ms > 0.0 {
            tokio::time::sleep(Duration::from_secs_f64(left_ms / 1_000.0)).await;
        }
        let (since, private_until) = {
            let front = lock(&self.front);
            (front.since, front.private_until(screen))
        };
        let none = || CaptureError("The screen sent no picture.".into());
        let ended = |_| CaptureError("Screen sharing has ended.".into());
        // A still screen sends no other, and this one can be older than the question.
        let first = timeout(FIRST_PICTURE, pictures.wait_for(Option::is_some)).await.map_err(|_| none())?;
        let newest = first.map_err(ended)?.clone().ok_or_else(none)?;
        let is_clean = private_until.is_none_or(|until| newest.taken_at > until);
        let wanted_from = from.max(since).max(private_until.unwrap_or(0.0));
        let awaited = pictures.wait_for(|picture| picture.as_ref().is_some_and(|picture| picture.taken_at > wanted_from));
        match timeout(if is_clean { NEXT_PICTURE } else { CLEAN_PICTURE }, awaited).await {
            Ok(picture) => picture.map_err(ended)?.clone().ok_or_else(none),
            Err(_) if is_clean => Ok(newest),
            Err(_) => {
                Err(CaptureError("Screen capture blocked: the last picture can show a password manager or a paused app.".into()))
            }
        }
    }

    fn reusable(&self, picture: &Arc<Picture>, desktop: &Desktop, display: &DisplayDescriptor) -> Option<ScreenFrame> {
        let last = lock(&self.last);
        let (frame, shown, window) = last.frame.as_ref()?;
        let same = Arc::ptr_eq(shown, picture) && window.as_ref() == desktop.front() && frame.display == *display;
        (same && monotonic_ms() - frame.monotonic_ms < REUSE_MS).then(|| frame.clone())
    }

    /// The name of the desktop, whose shortcuts differ, and those of the open applications, so that the
    /// model uses the exact ones.
    async fn surroundings(&self, desktop: &Desktop) -> String {
        let is_open_to_model = |window: &&Window| !holds_secrets(window) && self.paused.owner(&window.app_id).is_none();
        let mut names: Vec<String> = Vec::new();
        for window in desktop.windows.iter().filter(is_open_to_model) {
            let name = self.name(window).await;
            if !names.contains(&name) {
                names.push(name);
            }
        }
        // By name and not by stacking order, since frames are compared.
        names.sort();
        names.truncate(16);
        let desktop = self.programs.desktop().map(|name| format!("[Desktop] {name}"));
        let apps = (!names.is_empty()).then(|| format!("[Open Apps] {}", names.join(", ")));
        desktop.into_iter().chain(apps).collect::<Vec<_>>().join("\n")
    }

    async fn name(&self, window: &Window) -> String {
        self.programs.owner(&window.app_id).await.map_or_else(|| window.app_id.clone(), |app| app.name().to_owned())
    }
}

#[async_trait]
impl ScreenCapture for Capture {
    async fn latest_frame(&self) -> Result<ScreenFrame, CaptureError> {
        self.frame(false).await
    }

    async fn fresh_frame(&self) -> Result<ScreenFrame, CaptureError> {
        self.frame(true).await
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.follower.abort();
    }
}

impl Front {
    fn notice(&mut self, desktop: &Desktop, paused: &PausedApps) {
        let (front, now) = (desktop.front(), monotonic_ms());
        if !is_same_window(self.window.as_ref(), front) {
            self.since = now;
            self.window = front.cloned();
        }
        let is_private = |desktop: &Desktop, screen| {
            let has_secrets = desktop.front().is_some_and(|front| holds_secrets(front) && front.may_be_on(screen));
            has_secrets || paused.seen_on(desktop, screen).is_some()
        };
        let until = |screen| {
            // By the list as it is now: an application that the user has resumed may be in an old picture.
            let has_gone = is_private(&self.desktop, screen) && !is_private(desktop, screen);
            if has_gone { now } else { self.private_until(screen).unwrap_or(0.0) }
        };
        self.private_until = desktop.screens.iter().map(|screen| (screen.bounds, until(screen.bounds))).collect();
        self.desktop = desktop.clone();
    }

    /// Until when `screen` showed something private, if it ever did.
    fn private_until(&self, screen: Rect2D) -> Option<f64> {
        let known = self.private_until.iter().find(|(known, _)| *known == screen);
        known.map(|(_, until)| *until).filter(|until| *until > 0.0)
    }
}

fn mapping_of<'a>(display: &'a DisplayDescriptor, picture: &Picture) -> ImageMapping<'a> {
    ImageMapping { image_width: picture.width, image_height: picture.height, display }
}

/// The parts of the window that scroll, the way the model sees them, the largest first.
fn scroll_areas(controls: &Controls, picture: ImageMapping<'_>) -> String {
    const MOST: usize = 6;
    let mut areas: Vec<Rect2D> = controls.scroll_areas.iter().filter_map(|area| picture.rect_from_screen(*area)).collect();
    areas.sort_by(|a, b| (b.width * b.height).total_cmp(&(a.width * a.height)));
    let shown = areas.iter().take(MOST).map(|area| {
        let middle = area.center();
        format!("@({:.0},{:.0} {:.0}x{:.0})", middle.x, middle.y, area.width, area.height)
    });
    let shown = shown.collect::<Vec<_>>().join(", ");
    if shown.is_empty() { shown } else { format!("[Scroll areas] {shown}") }
}

pub(crate) fn holds_secrets(window: &Window) -> bool {
    classify(&window.app_id, "") == AppClass::Credentials
}

fn is_same_window(a: Option<&Window>, b: Option<&Window>) -> bool {
    a.map(|window| &window.id) == b.map(|window| &window.id)
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}
