//! Looks and clicks for a script. Before each look and each input it makes sure of what a normal click relies on:
//! the window that the model saw is still in front, and nothing asks for a secret.

use super::sight::{self, Area, Color, Target};
use super::{Ask, End, MAX_INPUTS, Reply, Sighting};
use crate::capture::{Capture, NEXT_PICTURE, Picture, Pictures};
use crate::executor::Executor;
use crate::windows::Desktop;
use cg_core::clock::monotonic_ms;
use cg_core::coordinates::ImageMapping;
use cg_core::key_chord::KeyChord;
use cg_core::models::{DesktopAction, DesktopActionKind, Point2D, Rect2D, ScreenFrame};
use cg_core::safety::{RiskTier, SafetyPolicy, Target as App};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::{Instant, timeout, timeout_at};
use tokio_util::sync::CancellationToken;

/// How often to ask whether a password field has the keyboard, which nothing reports by itself.
const GUARD_INTERVAL: Duration = Duration::from_millis(100);
/// A game may show a target for a moment after the click on it. Until then it is not found again.
const HIT_MS: f64 = 250.0;
/// A script may look at one picture this often before each further look waits a little for the next one.
const LOOKS_AT_ONE_PICTURE: usize = 16;
const NEXT_LOOK: Duration = Duration::from_millis(5);
/// How long the pointer takes to a target, until it has been measured.
const FIRST_TAP_MS: f64 = 10.0;

/// Then nothing keeps a script inside its window.
pub(super) const NO_PLACE: &str =
    "This desktop does not tell where its windows are, so scripts cannot run on it. Use normal actions.";

/// The window that a script was written for, on the screen that the model saw.
pub(super) struct Ground<'a> {
    capture: &'a Capture,
    frame: &'a ScreenFrame,
    window: &'a str,
    pictures: Pictures,
}

impl<'a> Ground<'a> {
    /// Fails with the reason if the screen is no longer what the model saw.
    pub(super) async fn new(capture: &'a Capture, frame: &'a ScreenFrame) -> Result<Self, String> {
        let window = frame.ground.as_ref().ok_or("No window is in front.")?;
        let pictures = capture.pictures(frame.display.bounds).ok_or("The screen is not shared with Skyplane.")?;
        let ground = Self { capture, frame, window: &window.window, pictures };
        ground.desktop().await.map(|_| ground)
    }

    /// Returns with the reason once the script may not go on.
    pub(super) async fn lost(&self) -> String {
        let mut reports = self.capture.windows.desktop();
        loop {
            if let Err(reason) = self.check(&reports.borrow_and_update()) {
                return reason;
            }
            if let Err(reason) = self.desktop().await {
                return reason;
            }
            // Whether the reports have ended is for `desktop` to tell.
            let _ = timeout(GUARD_INTERVAL, reports.changed()).await;
        }
    }

    /// The desktop and the window's place in the pictures, if the script may still see and use them.
    async fn desktop(&self) -> Result<(Desktop, Rect2D), String> {
        self.capture.guarded().await.map_err(|error| error.0)?;
        // The question about password fields takes a while, and another window may have come since.
        self.latest()
    }

    /// The same without a wait, so what follows at once cannot come after another window.
    fn latest(&self) -> Result<(Desktop, Rect2D), String> {
        let desktop = self.capture.windows.desktop().borrow().clone();
        self.check(&desktop).map(|place| (desktop, place))
    }

    /// The part of the window that the pictures show.
    fn check(&self, desktop: &Desktop) -> Result<Rect2D, String> {
        self.capture.keep_out_of_paused(desktop, self.frame.display.bounds).map_err(|error| error.0)?;
        let front = desktop.front().filter(|front| front.id == self.window);
        let front = front.ok_or("Another window came to the front.")?;
        if !desktop.screens.iter().any(|screen| screen.bounds == self.frame.display.bounds) {
            return Err("The screen changed its size or place.".into());
        }
        let content = front.content.ok_or(NO_PLACE)?;
        let place = self.mapping().rect_from_screen(content);
        let place = place.ok_or("The window is no longer on the screen that the script was written for.")?;
        let (left, top) = (place.min_x().max(0.0), place.min_y().max(0.0));
        let right = place.max_x().min(f64::from(self.frame.image_width));
        let bottom = place.max_y().min(f64::from(self.frame.image_height));
        Ok(Rect2D::new(left, top, right - left, bottom - top))
    }

    fn mapping(&self) -> ImageMapping<'a> {
        self.frame.into()
    }
}

/// Why something that a script asked for was not done.
enum Halt {
    /// The script gets this as an error.
    Mistake(String),
    End(End),
}

type Done<T> = Result<T, Halt>;

fn mistake<T>(what: impl Into<String>) -> Done<T> {
    Err(Halt::Mistake(what.into()))
}

fn stopped(reason: impl Into<String>) -> Halt {
    Halt::End(End::Stopped(reason.into()))
}

pub(super) struct Hands<'a> {
    ground: &'a Ground<'a>,
    executor: &'a Executor,
    cancel: &'a CancellationToken,
    pictures: Pictures,
    /// Clicks and key presses so far.
    inputs: usize,
    /// The last of them. An older picture does not show what it did.
    acted_at: f64,
    /// Where the last click hit a target, and when.
    hit: Option<(Rect2D, f64)>,
    /// How long the pointer takes to a target, on average.
    tap_ms: f64,
    /// When the picture of the last look was taken, and the looks at it.
    looked: (f64, usize),
}

impl<'a> Hands<'a> {
    pub(super) fn new(ground: &'a Ground<'a>, executor: &'a Executor, cancel: &'a CancellationToken) -> Self {
        let pictures = ground.pictures.clone();
        let (tap_ms, looked) = (FIRST_TAP_MS, (0.0, 0));
        Self { ground, executor, cancel, pictures, inputs: 0, acted_at: 0.0, hit: None, tap_ms, looked }
    }

    pub(super) fn inputs(&self) -> usize {
        self.inputs
    }

    /// Does what the script asks for, until something other than the script ends it.
    pub(super) async fn answer(&mut self, mut inbox: mpsc::UnboundedReceiver<Ask>) -> End {
        while let Some(ask) = inbox.recv().await {
            let answered = match ask {
                Ask::Color(at, reply) => pass(reply, self.color(at).await),
                Ask::WaitForColor { at, wanted, limit, reply } => {
                    pass(reply, self.wait_for_color(at, wanted, until(limit)).await)
                }
                Ask::WaitForChange { area, tolerance, limit, reply } => {
                    pass(reply, self.wait_for_change(area, tolerance, until(limit)).await)
                }
                Ask::Find { wanted, area, limit, is_moving, reply } => {
                    pass(reply, self.find(wanted, area, Instant::now() + limit, is_moving).await)
                }
                Ask::Click(target, reply) => pass(reply, self.click(target).await),
                Ask::Press { key, hold, reply } => pass(reply, self.press(&key, hold).await),
                Ask::Wait(time, reply) => {
                    tokio::time::sleep(time).await;
                    pass(reply, Ok(()))
                }
            };
            if let Err(end) = answered {
                return end;
            }
        }
        // The script asks for nothing any more, so it is about to end.
        std::future::pending().await
    }

    async fn color(&mut self, at: Point2D) -> Done<String> {
        let (x, y) = self.pixel(at)?;
        let [red, green, blue] = self.look().await?.color(x, y);
        Ok(format!("#{red:02X}{green:02X}{blue:02X}"))
    }

    /// `false` if the time ran out.
    async fn wait_for_color(&mut self, at: Point2D, wanted: Color, until: Option<Instant>) -> Done<bool> {
        let (x, y) = self.pixel(at)?;
        let mut picture = self.look().await?;
        while !wanted.matches(picture.color(x, y)) {
            let Some(next) = self.next(&picture, until).await? else { return Ok(false) };
            picture = next;
        }
        Ok(true)
    }

    /// `false` if the time ran out.
    async fn wait_for_change(&mut self, area: Area, tolerance: u8, until: Option<Instant>) -> Done<bool> {
        let before = self.look().await?;
        if area.within(Area::of(&before)).is_empty() {
            return mistake("that area is outside the picture");
        }
        let mut picture = before.clone();
        while !sight::has_changed(&before, &picture, area, tolerance) {
            let Some(next) = self.next(&picture, until).await? else { return Ok(false) };
            picture = next;
        }
        Ok(true)
    }

    async fn find(&mut self, wanted: Color, area: Option<Area>, until: Instant, is_moving: bool) -> Done<Option<Sighting>> {
        let window = Area::new(self.desktop().await?.1);
        // Nothing outside the window can be clicked, so it must not hide a target inside.
        let area = area.map_or(window, |area| area.within(window));
        if area.is_empty() {
            return mistake("that area is outside the window");
        }
        let mut picture = self.look().await?;
        loop {
            let hit = self.hit.filter(|(_, at)| monotonic_ms() < at + HIT_MS);
            if let Some(target) = search(picture.clone(), area, wanted, hit.map(|(place, _)| place)).await? {
                let sighting = Sighting { target, velocity: Point2D::default(), seen_at: picture.taken_at };
                if !is_moving {
                    return Ok(Some(sighting));
                }
                // A still screen sends no other picture, and then nothing moves.
                let Some(next) = self.next(&picture, Some(Instant::now() + NEXT_PICTURE)).await? else {
                    return Ok(Some(sighting));
                };
                let later = search(next.clone(), area, wanted, hit.map(|(place, _)| place)).await?;
                if let Some(moving) = later.and_then(|later| sighting.followed_by(later, next.taken_at)) {
                    return Ok(Some(moving));
                }
                picture = next;
                if Instant::now() < until {
                    continue;
                }
                return Ok(None);
            }
            // What was just hit may be found again then, and a still screen sends no picture for it.
            let again = hit.map(|(_, at)| Instant::now() + milliseconds(at + HIT_MS - monotonic_ms()));
            match self.next(&picture, Some(again.map_or(until, |again| again.min(until)))).await? {
                Some(next) => picture = next,
                None if Instant::now() < until => {}
                None => return Ok(None),
            }
        }
    }

    async fn click(&mut self, sighting: Sighting) -> Done<()> {
        let (_, place) = self.desktop().await?;
        let mut at = sighting.target.at;
        if sighting.velocity != Point2D::default() {
            at = ahead(sighting, self.tap_ms, place);
        }
        let failed = |error| Halt::End(End::Failed(error));
        let on_screen = self.free(at)?;
        let started = Instant::now();
        self.executor.jump(on_screen, self.cancel).await.map_err(failed)?;
        // The windows may have changed while the pointer was on its way.
        self.free(at)?;
        self.count()?;
        self.tap_ms = self.tap_ms * 0.7 + started.elapsed().as_secs_f64() * 1_000.0 * 0.3;
        self.executor.tap(self.cancel).await.map_err(failed)?;
        self.acted_at = monotonic_ms();
        let Rect2D { x, y, width, height } = sighting.target.place;
        let moved = Point2D::new(at.x - sighting.target.at.x, at.y - sighting.target.at.y);
        self.hit = (width > 0.0).then_some((Rect2D::new(x + moved.x, y + moved.y, width, height), self.acted_at));
        Ok(())
    }

    /// Where `at` is on the screen, if a click there meets the script's window as things are now.
    fn free(&self, at: Point2D) -> Done<Point2D> {
        self.pixel(at)?;
        let (desktop, place) = self.ground.latest().map_err(stopped)?;
        let shown = format!("({:.0}, {:.0})", at.x, at.y);
        if !place.contains(at) {
            return mistake(format!("{shown} is outside the window"));
        }
        let on_screen = self.ground.mapping().to_screen(at);
        if desktop.is_covered_at(on_screen) {
            return mistake(format!("another window lies over {shown}, or could"));
        }
        Ok(on_screen)
    }

    async fn press(&mut self, key: &str, hold: Duration) -> Done<()> {
        self.desktop().await?;
        let action = DesktopAction { key: Some(key.into()), ..DesktopAction::new(DesktopActionKind::PressKey) };
        let frame = self.ground.frame;
        let app = App { app_name: &frame.frontmost_app, app_id: &frame.frontmost_app_id, window_title: &frame.window_title };
        // The user agreed to a script and not to each of its keys, so none that needs their word is pressed.
        let risk = SafetyPolicy::new("").assess(&action, app, "");
        if !matches!(risk.tier, RiskTier::Safe | RiskTier::Reversible) {
            return mistake(format!("a script may not press {key}: {}", risk.reason));
        }
        let Some(chord) = KeyChord::parse(key, &[]) else { return mistake(format!("there is no key {key}")) };
        self.count()?;
        let held = self.executor.hold_chord(&chord, hold.as_secs_f64() * 1_000.0, self.cancel).await;
        self.acted_at = monotonic_ms();
        match held {
            Ok(true) => Ok(()),
            Ok(false) => mistake(format!("the keyboard has no key {key}")),
            Err(error) => Err(Halt::End(End::Failed(error))),
        }
    }

    fn count(&mut self) -> Done<()> {
        if self.inputs >= MAX_INPUTS {
            return Err(Halt::End(End::InputsUp));
        }
        self.inputs += 1;
        Ok(())
    }

    fn pixel(&self, at: Point2D) -> Done<(u32, u32)> {
        let ScreenFrame { image_width, image_height, .. } = *self.ground.frame;
        if at.x >= 0.0 && at.y >= 0.0 && at.x < f64::from(image_width) && at.y < f64::from(image_height) {
            return Ok((at.x as u32, at.y as u32));
        }
        mistake(format!("({:.0}, {:.0}) is outside the picture, which is {image_width} x {image_height}", at.x, at.y))
    }

    async fn desktop(&self) -> Done<(Desktop, Rect2D)> {
        self.ground.desktop().await.map_err(stopped)
    }

    /// The screen as it is now, with what the last input did.
    async fn look(&mut self) -> Done<Arc<Picture>> {
        self.desktop().await?;
        let (seen, looks) = self.looked;
        if looks >= LOOKS_AT_ONE_PICTURE {
            let is_new = |picture: &Option<Arc<Picture>>| picture.as_ref().is_some_and(|picture| picture.taken_at > seen);
            // Without a new one, the old one still shows the screen.
            let _ = timeout(NEXT_LOOK, self.pictures.wait_for(is_new)).await;
        }
        // Where nothing has changed for that long after an input, it did nothing that shows.
        let is_recent = monotonic_ms() - self.acted_at < NEXT_PICTURE.as_secs_f64() * 1_000.0;
        let from = if is_recent { self.acted_at } else { 0.0 };
        let screen = self.ground.frame.display.bounds;
        let picture = self.ground.capture.current_picture(&mut self.pictures, screen, from).await;
        let picture = picture.map_err(|error| stopped(error.0))?;
        self.looked = (picture.taken_at, if picture.taken_at > seen { 1 } else { looks + 1 });
        self.checked(picture)
    }

    /// The next picture after `last`. `None` if none comes in time.
    async fn next(&mut self, last: &Picture, until: Option<Instant>) -> Done<Option<Arc<Picture>>> {
        // A picture that is there already would otherwise count, however late it is.
        if until.is_some_and(|until| Instant::now() >= until) {
            return Ok(None);
        }
        let newer = self.pictures.wait_for(|picture| picture.as_ref().is_some_and(|picture| picture.taken_at > last.taken_at));
        let newer = match until {
            Some(until) => match timeout_at(until, newer).await {
                Ok(newer) => newer,
                Err(_) => return Ok(None),
            },
            None => newer.await,
        };
        let picture = newer.map_err(|_| stopped("Screen sharing has ended."))?.clone();
        self.desktop().await?;
        picture.map(|picture| self.checked(picture)).transpose()
    }

    /// Places in the picture mean something else once its size changes.
    fn checked(&self, picture: Arc<Picture>) -> Done<Arc<Picture>> {
        let frame = self.ground.frame;
        if (picture.width, picture.height) != (frame.image_width, frame.image_height) {
            return Err(stopped("The screen changed its size."));
        }
        Ok(picture)
    }
}

impl Sighting {
    /// The same thing at a later time, with its speed. `None` if it is another one: nothing that can be hit gets
    /// far beyond its own size from one picture to the next, or changes that size much.
    fn followed_by(self, later: Target, seen_at: f64) -> Option<Self> {
        let (before, after) = (self.target.place, later.place);
        let (from, to) = (before.center(), after.center());
        let size = before.width.max(before.height);
        let is_same_size = (size / 2.0..=size * 2.0).contains(&after.width.max(after.height));
        let seconds = (seen_at - self.seen_at) / 1_000.0;
        (is_same_size && from.distance(to) <= size * 3.0 && seconds > 0.0).then(|| Self {
            target: later,
            velocity: Point2D::new((to.x - from.x) / seconds, (to.y - from.y) / seconds),
            seen_at,
        })
    }
}

/// Where something that moves will be when the pointer gets there, but no farther than the edge of `place`.
fn ahead(sighting: Sighting, tap_ms: f64, place: Rect2D) -> Point2D {
    let seconds = (monotonic_ms() - sighting.seen_at + tap_ms) / 1_000.0;
    let (at, velocity) = (sighting.target.at, sighting.velocity);
    let within = |value: f64, from: f64, to: f64| value.min(to - 1.0).max(from);
    Point2D::new(
        within(at.x + velocity.x * seconds, place.min_x(), place.max_x()),
        within(at.y + velocity.y * seconds, place.min_y(), place.max_y()),
    )
}

/// Off the async threads, since it goes through every pixel.
async fn search(picture: Arc<Picture>, area: Area, wanted: Color, ignored: Option<Rect2D>) -> Done<Option<Target>> {
    let found = tokio::task::spawn_blocking(move || sight::find(&picture, area, wanted, ignored)).await;
    found.map_err(|_| stopped("The picture could not be searched."))
}

fn pass<T>(reply: Reply<T>, done: Done<T>) -> Result<(), End> {
    let answer = match done {
        Ok(answer) => Ok(answer),
        Err(Halt::Mistake(what)) => Err(what),
        Err(Halt::End(end)) => return Err(end),
    };
    // It fails only for a script that is ending, which needs no answer.
    let _ = reply.send(answer);
    Ok(())
}

fn until(limit: Option<Duration>) -> Option<Instant> {
    limit.map(|limit| Instant::now() + limit)
}

fn milliseconds(time: f64) -> Duration {
    Duration::from_secs_f64(time.max(0.0) / 1_000.0)
}
