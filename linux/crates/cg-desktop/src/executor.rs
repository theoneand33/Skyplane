//! Carries out the model's actions on the desktop.
//!
//! A click happens only after the desktop has reported the pointer on its target, and typing only while the
//! same window stays in front. Whatever is held down is released on every way out.

mod control;
mod gestures;
mod keyboard;
mod pointer;
mod way_back;

pub use way_back::LateReturn;

use crate::apps::{Application, Programs};
use crate::input::{Input, InputError};
use crate::media::Media;
use crate::paused::PausedApps;
use crate::windows::{Pointer, PointerPosition, Windows};
use async_trait::async_trait;
use cg_core::clock::monotonic_ms;
use cg_core::coordinates::ImageMapping;
use cg_core::desktop_control::DesktopControl;
use cg_core::held_input::{HeldInput, HeldInputs};
use cg_core::models::{ActionOutcome, DesktopAction, DesktopActionKind, Point2D, ScreenFrame};
use cg_core::ports::{DesktopError, DesktopExecutor, Installed, Pieces, WayBack};
use cg_core::trace::{self, Stage};
use keyboard::Stroke;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::sync::watch;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

/// How long a new program may take to show its window.
const LAUNCH_LIMIT: Duration = Duration::from_secs(10);
/// How long to look for the browser after a web address was opened.
const BROWSER_LIMIT: Duration = Duration::from_secs(3);
/// How long a window may take to come to the front.
const FOCUS_LIMIT: Duration = Duration::from_millis(1500);
/// A scroll that does not say how far, in pixels of the picture.
const DEFAULT_SCROLL: f64 = -240.0;
/// How far the pointer must be from where Skyplane left it before that is the user's doing.
const TAKEOVER_DISTANCE: f64 = 24.0;

pub struct Executor {
    reduced_motion: tokio::sync::watch::Receiver<bool>,
    input: Arc<dyn Input>,
    windows: Arc<dyn Windows>,
    pointer: Pointer,
    programs: Arc<dyn Programs>,
    /// `None` if this desktop does not let programs control what plays.
    media: Option<Arc<dyn Media>>,
    paused: PausedApps,
    held: HeldInputs,
    /// Where `prepare_pointer` left the pointer, and for which action.
    prepared: Mutex<Option<(String, Point2D, Instant)>>,
    /// Where the pointer rests after Skyplane moved it, as [`PointerPosition::without_warps`]. `None` while it moves.
    resting: watch::Sender<Option<Point2D>>,
    late: LateReturn,
}

impl Executor {
    pub fn with_reduced_motion(mut self, reduced: tokio::sync::watch::Receiver<bool>) -> Self {
        self.reduced_motion = reduced;
        self
    }

    pub fn with_media(self, media: Option<Arc<dyn Media>>) -> Self {
        Self { media, ..self }
    }

    /// Sends nothing to these applications.
    pub fn with_paused(self, paused: PausedApps) -> Self {
        Self { paused, ..self }
    }

    /// Goes on with what an executor before this one has begun.
    pub fn with_late_return(self, late: LateReturn) -> Self {
        Self { late, ..self }
    }

    pub fn new(input: Arc<dyn Input>, windows: Arc<dyn Windows>, pointer: Pointer, programs: Arc<dyn Programs>) -> Self {
        Self {
            reduced_motion: tokio::sync::watch::channel(false).1,
            input,
            windows,
            pointer,
            programs,
            media: None,
            paused: PausedApps::default(),
            held: HeldInputs::default(),
            prepared: Mutex::default(),
            resting: watch::Sender::default(),
            late: LateReturn::default(),
        }
    }

    /// Returns when the user moves the pointer away from where Skyplane put it. Wayland does not
    /// let an application see the user's keys or tell real from synthetic events, so there this is the
    /// one sign of a takeover. Exclude the displacement from changes of focus.
    pub async fn user_takes_over(&self) {
        let mut pointer = self.pointer.clone();
        while pointer.changed().await.is_ok() {
            let (now, rest) = (*pointer.borrow_and_update(), *self.resting.borrow());
            if let (Some(now), Some(rest)) = (now, rest)
                && now.without_warps().distance(rest) > TAKEOVER_DISTANCE
            {
                self.resting.send_replace(None);
                return;
            }
        }
        // Without reports there is nothing to notice.
        std::future::pending().await
    }

    /// Notes that Skyplane left the pointer on `at`.
    fn rest(&self, at: Point2D) {
        let here = self.pointer.borrow().map_or(at.into(), |place| PointerPosition { at, ..place });
        self.resting.send_replace(Some(here.without_warps()));
    }

    async fn perform(
        &self,
        action: &DesktopAction,
        frame: &ScreenFrame,
        cancel: &CancellationToken,
    ) -> Result<ActionOutcome, DesktopError> {
        use DesktopActionKind as Kind;
        let done = |detail: String| Ok(ActionOutcome::success(action, detail));
        let place = |point: Option<Point2D>| place(point, frame);
        if reaches_window(action) {
            self.keep_out_of_paused(frame)?;
        }
        match action.kind {
            Kind::Wait => {
                let wait = action.duration_ms.unwrap_or(250).clamp(10, 5_000);
                pause(wait as f64, cancel).await?;
                done(format!("Waited {wait} ms"))
            }
            Kind::OpenApp => {
                let name = named(action)?;
                self.late.give_up();
                trace::mark(Stage::InputDispatched);
                if is_address(name) {
                    return done(self.open_url(name, cancel).await?);
                }
                self.open(name, cancel).await?;
                done(format!("Opened {name}"))
            }
            Kind::FocusApp => {
                let name = named(action)?;
                self.late.give_up();
                trace::mark(Stage::InputDispatched);
                self.open(name, cancel).await?;
                done(format!("Focused {name}"))
            }
            Kind::Move => {
                let to = place(action.primary_point())?;
                self.bring_pointer(to, &action.id, cancel).await?;
                done(format!("Moved pointer to {}", show(to)))
            }
            Kind::Click | Kind::DoubleClick | Kind::RightClick => {
                let at = place(action.primary_point())?;
                let held = self.modifier_keys(&action.modifiers)?;
                self.click(at, action.kind, &held, &action.id, cancel).await?;
                let verb = match action.kind {
                    Kind::DoubleClick => "Double-clicked",
                    Kind::RightClick => "Right-clicked",
                    _ => "Clicked",
                };
                let with =
                    if action.modifiers.is_empty() { String::new() } else { format!(" with {}", action.modifiers.join("+")) };
                done(format!("{verb} {}{with}", show(at)))
            }
            Kind::Drag if action.is_file_drop() => {
                // A drag starts only from a press on a window of the application's own.
                let detail = "Skyplane cannot drop files itself yet. Nothing was changed. \
                              Use the application's file picker, or drag the file from a file manager window.";
                Ok(ActionOutcome { safe_to_replan: true, ..ActionOutcome::failure(action, detail) })
            }
            Kind::Drag
                if action.strokes.as_ref().is_none_or(Vec::is_empty) && action.points.as_ref().is_none_or(|p| p.len() < 3) =>
            {
                let (from, to) = (place(action.start())?, place(action.end())?);
                self.drag(from, to, frame.display.bounds, &action.id, cancel).await?;
                done(format!("Dragged {} -> {}", show(from), show(to)))
            }
            Kind::Drag | Kind::DrawPath => {
                let strokes = action.resolved_strokes();
                if strokes.is_empty() {
                    return Err(DesktopError::Failed(format!("{} needs points or strokes", action.kind.as_str())));
                }
                let mapping = ImageMapping::from(frame);
                let strokes: Vec<Vec<Point2D>> =
                    strokes.iter().map(|stroke| stroke.iter().map(|point| mapping.to_screen(*point)).collect()).collect();
                let points = self.draw(&strokes, frame.display.bounds, cancel).await?;
                done(format!("Drew {} stroke(s) with {points} points", strokes.len()))
            }
            Kind::Scroll => {
                if action.start().is_some() {
                    self.bring_pointer(place(action.start())?, &action.id, cancel).await?;
                }
                // The model's positive numbers mean up and left, as a wheel turns.
                let (across, along) = match (action.delta_x, action.delta_y) {
                    (None, None) => (0.0, DEFAULT_SCROLL),
                    (x, y) => (x.unwrap_or(0.0), y.unwrap_or(0.0)),
                };
                // A zoom has no distance on the picture.
                let (width, height) = if action.modifiers.is_empty() { ImageMapping::from(frame).scale() } else { (1.0, 1.0) };
                let (x, y) = (-across * width, -along * height);
                self.scroll(x, y, &action.modifiers, cancel).await?;
                // Only the engine sees how far the view goes for it.
                let (along, across) = (direction(y, "down", "up"), direction(x, "right", "left"));
                done(format!("Asked for a scroll {along} {across}").trim().to_owned())
            }
            Kind::TypeText => {
                let text = action.text.as_deref().filter(|text| !text.is_empty());
                let text = text.ok_or_else(|| DesktopError::Failed("typeText needs text".into()))?;
                self.type_text(text, cancel).await?;
                done(format!("Typed {} chars", text.chars().count()))
            }
            Kind::PressKey => {
                let key = action.key.as_deref().unwrap_or_default();
                self.press_chord(key, &action.modifiers, cancel).await?;
                let chord: Vec<&str> = action.modifiers.iter().map(String::as_str).chain([key]).collect();
                done(format!("Pressed {}", chord.join("+")))
            }
            Kind::SystemNotify => {
                let message = action.text.as_deref().unwrap_or(&action.reason);
                let title = action.app_name.as_deref().unwrap_or("Skyplane");
                self.programs.notify(title, message).await.map_err(|error| DesktopError::Failed(error.0))?;
                done(format!("Showed the notification: {message}"))
            }
            Kind::Control => self.control(action, frame, cancel).await,
            // The engine does it in steps, since it has to look after each.
            Kind::ScrollTo => Err(DesktopError::Failed("A scroll to something needs a shared screen".into())),
            // It needs eyes as well, so `SharedDesktop` runs it.
            Kind::RunScript => Err(DesktopError::Failed("A script needs a shared screen".into())),
            Kind::Annotate | Kind::ClearAnnotations | Kind::RunRoutine | Kind::Watch | Kind::Finish => {
                done("Handled by the engine".into())
            }
        }
    }

    /// Fails if input for `frame` could reach a paused application.
    fn keep_out_of_paused(&self, frame: &ScreenFrame) -> Result<(), DesktopError> {
        let reason = self.paused.on_screen(&self.windows.desktop().borrow(), frame.display.bounds);
        reason.map_or(Ok(()), |reason| Err(DesktopError::Failed(reason)))
    }

    /// Fails if `app` is paused, or another entry of the same program is.
    fn may_open(&self, app: &Application) -> Result<(), DesktopError> {
        let ids = [Some(&app.id), app.window_class.as_ref()];
        let paused = ids.into_iter().flatten().find_map(|id| self.paused.owner(id));
        paused
            .map_or(Ok(()), |name| Err(DesktopError::Failed(format!("{name} is one of your paused apps, so it was not opened"))))
    }

    /// Fails if a web address could open in a paused browser.
    async fn may_open_addresses(&self) -> Result<(), DesktopError> {
        if self.paused.is_empty() {
            return Ok(());
        }
        let unknown = "Skyplane cannot tell which browser is the default one, and it could be one of your paused apps";
        self.may_open(&self.programs.browser().await.ok_or_else(|| DesktopError::Failed(unknown.into()))?)
    }

    /// Brings an application's window to the front, starting it if it does not run.
    async fn open(&self, name: &str, cancel: &CancellationToken) -> Result<(), DesktopError> {
        let app = self.programs.find(name).await;
        let app =
            app.ok_or_else(|| DesktopError::Failed(format!("No installed application, or more than one, is called {name}")))?;
        self.may_open(&app)?;
        let running = self.windows.desktop().borrow().windows.iter().rev().find(|window| app.owns(&window.app_id)).cloned();
        let limit = match running {
            Some(window) => {
                self.windows.activate(&window).await;
                FOCUS_LIMIT
            }
            None => {
                self.programs.start(&app).await.map_err(|error| DesktopError::Failed(error.0))?;
                LAUNCH_LIMIT
            }
        };
        self.wait_for_front(&app, limit, cancel).await
    }

    /// Opens a web address and brings the browser to the front, which a running one often does not do itself.
    /// The address is open even if the browser is not seen there: another program may have taken it, or its
    /// windows have a name that is not known. Opening it again would not help, so that is no failure.
    async fn open_url(&self, url: &str, cancel: &CancellationToken) -> Result<String, DesktopError> {
        self.may_open_addresses().await?;
        self.programs.open_url(url).await.map_err(|error| DesktopError::Failed(error.0))?;
        let (browser, paused) = tokio::join!(self.programs.browser(), pause(350.0, cancel));
        paused?;
        let Some(browser) = browser else { return Ok(format!("Opened URL {url}")) };
        match self.wait_for_front(&browser, BROWSER_LIMIT, cancel).await {
            Ok(()) => Ok(format!("Opened URL {url}")),
            Err(DesktopError::Failed(detail)) => Ok(format!("Opened URL {url}, but {detail}")),
            Err(DesktopError::Cancelled) => Err(DesktopError::Cancelled),
        }
    }

    async fn wait_for_front(&self, app: &Application, limit: Duration, cancel: &CancellationToken) -> Result<(), DesktopError> {
        let mut desktop = self.windows.desktop();
        let deadline = tokio::time::sleep(limit);
        tokio::pin!(deadline);
        let mut asked = false;
        loop {
            let waiting = {
                let desktop = desktop.borrow_and_update();
                if desktop.front().is_some_and(|window| app.owns(&window.app_id)) {
                    return Ok(());
                }
                desktop.windows.iter().rev().find(|window| app.owns(&window.app_id)).cloned()
            };
            // The desktop may open a new window behind the current one, so that it does not take the keys.
            if let Some(window) = waiting
                && !std::mem::replace(&mut asked, true)
            {
                self.windows.activate(&window).await;
            }
            tokio::select! {
                () = cancel.cancelled() => return Err(DesktopError::Cancelled),
                () = &mut deadline => return Err(DesktopError::Failed(format!("{} did not come to the front", app.name()))),
                changed = desktop.changed() => changed.map_err(|_| DesktopError::Failed("The desktop no longer reports its windows".into()))?,
            }
        }
    }

    fn press(&self, input: HeldInput) -> Result<(), DesktopError> {
        self.held.press(input);
        self.send(input, true)
    }

    /// Releases an input unless an interruption already did.
    fn release(&self, input: HeldInput) -> Result<(), DesktopError> {
        if self.held.release(input) { self.send(input, false) } else { Ok(()) }
    }

    fn send(&self, input: HeldInput, pressed: bool) -> Result<(), DesktopError> {
        trace::mark(Stage::InputDispatched);
        match input {
            HeldInput::Key(key) => self.input.key(key, pressed),
            HeldInput::Button(button) => self.input.button(button, pressed),
        }
        .map_err(failed)
    }

    pub(crate) fn release_all(&self) {
        for input in self.held.drain() {
            // Nothing is left to try if the desktop took the devices away. It releases them itself.
            let _ = self.send(input, false);
        }
    }
}

#[async_trait]
impl DesktopExecutor for Executor {
    async fn execute(
        &self,
        action: &DesktopAction,
        frame: &ScreenFrame,
        cancel: &CancellationToken,
    ) -> Result<ActionOutcome, DesktopError> {
        if cancel.is_cancelled() {
            return Err(DesktopError::Cancelled);
        }
        let started = monotonic_ms();
        let result = self.perform(action, frame, cancel).await;
        if result.is_err() {
            self.release_all();
        }
        result.map(|outcome| ActionOutcome { duration_ms: monotonic_ms() - started, ..outcome })
    }

    async fn release_all_held_inputs(&self) {
        self.release_all();
    }

    async fn installed(&self, name: &str) -> Installed {
        self.programs.installed(name).await
    }

    async fn can(&self, control: DesktopControl) -> bool {
        self.can_control(control).await
    }

    fn pointer(&self) -> Option<Point2D> {
        self.pointer.borrow().map(|place| place.at)
    }

    async fn way_back(&self, action: &DesktopAction) -> Option<WayBack> {
        self.way_back_from(action).await
    }

    async fn go_back(&self, way: &WayBack) {
        self.return_to(way).await;
    }

    async fn prepare_pointer(
        &self,
        action: &DesktopAction,
        frame: &ScreenFrame,
        cancel: &CancellationToken,
    ) -> Result<bool, DesktopError> {
        use DesktopActionKind as Kind;
        let target = match action.kind {
            Kind::Click | Kind::DoubleClick | Kind::RightClick | Kind::Move | Kind::Scroll | Kind::ScrollTo => {
                action.primary_point()
            }
            // Curved drags and file drops place the pointer themselves.
            Kind::Drag if !action.is_file_drop() && action.strokes.is_none() && action.points.is_none() => action.start(),
            _ => None,
        };
        let Some(target) = target else {
            *self.prepared() = None;
            return Ok(false);
        };
        self.keep_out_of_paused(frame)?;
        let target = place(Some(target), frame)?;
        let arrived = self.bring_pointer(target, &action.id, cancel).await?;
        *self.prepared() = Some((action.id.clone(), target, arrived));
        Ok(true)
    }

    async fn type_pieces(&self, pieces: Pieces, cancel: &CancellationToken) -> (usize, Result<(), DesktopError>) {
        if let Some(reason) = self.paused.in_front(&self.windows.desktop().borrow()) {
            return (0, Err(DesktopError::Failed(reason)));
        }
        let (typed, result) = self.type_as_it_comes(pieces, cancel).await;
        if result.is_err() {
            self.release_all();
        }
        (typed, result)
    }

    fn scrolls_short(&self) -> bool {
        self.input.scrolls_short()
    }

    fn left_out(&self, text: &str) -> String {
        text.chars().filter(|c| matches!(self.stroke(*c), Ok(Stroke::Nothing))).collect()
    }
}

impl Executor {
    fn prepared(&self) -> std::sync::MutexGuard<'_, Option<(String, Point2D, Instant)>> {
        self.prepared.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Whether `action` is for a window that is open now. What opens one is checked by its name.
fn reaches_window(action: &DesktopAction) -> bool {
    use DesktopActionKind as Kind;
    match action.kind {
        Kind::Control => matches!(action.control, Some(DesktopControl::Window(_))),
        kind => kind.uses_coordinates() || matches!(kind, Kind::Scroll | Kind::TypeText | Kind::PressKey),
    }
}

/// The screen point of a point on the frame.
fn place(point: Option<Point2D>, frame: &ScreenFrame) -> Result<Point2D, DesktopError> {
    let point = point.ok_or_else(|| DesktopError::Failed("The action has no x/y coordinates".into()))?;
    if !point.x.is_finite() || !point.y.is_finite() {
        return Err(DesktopError::Failed("The coordinates are not numbers".into()));
    }
    Ok(ImageMapping::from(frame).to_screen(point))
}

fn named(action: &DesktopAction) -> Result<&str, DesktopError> {
    let name = action.app_name.as_deref().map(str::trim).filter(|name| !name.is_empty());
    name.ok_or_else(|| DesktopError::Failed(format!("{} needs an application name", action.kind.as_str())))
}

/// Whether this names something on the web instead of an application.
fn is_address(name: &str) -> bool {
    name.starts_with("https://") || name.starts_with("http://")
}

fn show(point: Point2D) -> String {
    format!("({:.0}, {:.0})", point.x, point.y)
}

fn direction(amount: f64, forward: &str, back: &str) -> String {
    match amount {
        0.0 => String::new(),
        amount if amount > 0.0 => format!("{forward} {amount:.0}"),
        amount => format!("{back} {:.0}", -amount),
    }
}

fn failed(error: InputError) -> DesktopError {
    DesktopError::Failed(error.0)
}

async fn pause(milliseconds: f64, cancel: &CancellationToken) -> Result<(), DesktopError> {
    tokio::select! {
        biased;
        () = cancel.cancelled() => Err(DesktopError::Cancelled),
        () = tokio::time::sleep(Duration::from_secs_f64(milliseconds.max(0.0) / 1000.0)) => Ok(()),
    }
}
