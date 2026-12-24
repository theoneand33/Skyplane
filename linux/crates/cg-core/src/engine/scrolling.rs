//! Scrolls by a part of what scrolls, sees how far that went, and goes on until a text or the end is there.

use super::Shared;
use super::fence::{is_unchanged, same_geometry};
use crate::clock::monotonic_ms;
use crate::controls::{Control, Controls};
use crate::coordinates::ImageMapping;
use crate::desktop_request::{Amount, Scrolling, Way};
use crate::models::{ActionOutcome, DesktopAction, DesktopActionKind as Kind, Point2D, Rect2D, ScreenFrame};
use crate::movement::{Axis, Movement};
use crate::ports::DesktopError;
use crate::text::fold_words;
use tokio_util::sync::CancellationToken;

/// How long "more" still means the last scroll.
const MEMORY_MS: f64 = 120_000.0;
/// The least that a scroll asks for, in screen points. Many programs do nothing for less.
const LEAST: f64 = 30.0;
/// A step towards a text, in views. The rest is seen twice, so that no line is missed. The first step is shorter,
/// because some programs go further than they are asked to.
const STEP: f64 = 0.8;
const FIRST_STEP: f64 = 0.3;
/// A step towards the end, in views.
const LEAP: f64 = 5.0;
/// A step of a scroll to read along with.
const SLOW: f64 = 0.08;
/// How long to look for a text, how long to go towards the end, and how long a slow scroll takes at most. The end cannot
/// be told from a page on which something else moves.
const SEARCH_MS: i64 = 30_000;
const LEAP_MS: i64 = 10_000;
const SLOW_MS: i64 = 120_000;
/// So many steps in a row without a change are the end. One can be empty space, or a slow application.
const STILL: usize = 2;

/// What "more" and "back a bit" refer to.
#[derive(Debug, Clone)]
pub(super) struct LastScroll {
    action: DesktopAction,
    /// Counted from the corner of the window, which may move.
    place: Point2D,
    window: String,
    at_ms: f64,
}

impl LastScroll {
    /// What `action` leaves for the next instruction. `None` if it scrolls nothing.
    pub fn of(action: &DesktopAction, frame: &ScreenFrame) -> Option<Self> {
        let scrolls = action.kind.scrolls() && action.modifiers.is_empty();
        let at = ImageMapping::from(frame).to_screen(action.start().filter(|_| scrolls)?);
        let corner = frame.controls.as_ref()?.window;
        let place = Point2D::new(at.x - corner.x, at.y - corner.y);
        Some(Self { action: action.clone(), place, window: window(frame).to_owned(), at_ms: monotonic_ms() })
    }

    fn counts_on(&self, frame: &ScreenFrame) -> bool {
        self.window == window(frame) && monotonic_ms() - self.at_ms < MEMORY_MS
    }

    /// Where that is on the screen now. If the window has become too small for it, where a new scroll would go.
    fn place_in(&self, controls: &Controls) -> Point2D {
        let place = Point2D::new(controls.window.x + self.place.x, controls.window.y + self.place.y);
        if controls.window.contains(place) { place } else { controls.spot_in(controls.scroll_area()) }
    }
}

fn way_of(action: &DesktopAction) -> Way {
    let (x, y) = (action.delta_x.unwrap_or(0.0), action.delta_y.unwrap_or(0.0));
    match (x.abs() > y.abs(), x > 0.0, y > 0.0) {
        (true, true, _) => Way::Left,
        (true, false, _) => Way::Right,
        (false, _, true) => Way::Up,
        (false, _, false) => Way::Down,
    }
}

/// The front window, by the desktop's own id if there is one.
fn window(frame: &ScreenFrame) -> &str {
    frame.ground.as_ref().map_or(&frame.frontmost_app_id, |ground| &ground.window)
}

/// The action for what the user said, with what to show meanwhile. `None` if there is nothing it could refer
/// to, or nothing is known about the window. `pointer` is where the user left it.
pub(super) fn plan(
    scrolling: Scrolling,
    frame: &ScreenFrame,
    last: Option<&LastScroll>,
    pointer: Option<Point2D>,
) -> Option<(String, DesktopAction)> {
    let controls = frame.controls.as_ref()?;
    let last = last.filter(|last| last.counts_on(frame));
    let place = last.map(|last| last.place_in(controls));
    let refers = matches!(scrolling, Scrolling::Again { .. } | Scrolling::On(None));
    let area = if refers {
        area_at(controls, place?)
    } else {
        [pointer, place].into_iter().flatten().find_map(|at| controls.scroll_area_at(at)).unwrap_or(controls.scroll_area())
    };
    let at = if refers { place? } else { controls.spot_in(area) };
    let (way, distance) = match scrolling {
        Scrolling::By { way, amount } => (way, Some(amount)),
        Scrolling::ToEnd(way) => (way, None),
        Scrolling::On(way) => (way.or_else(|| Some(way_of(&last?.action)))?, None),
        Scrolling::Again { amount, is_back } => {
            let way = way_of(&last?.action);
            (if is_back { way.back() } else { way }, amount.or(Some(Amount::Half)))
        }
    };
    let kind = if distance.is_some() { Kind::Scroll } else { Kind::ScrollTo };
    let mapping = ImageMapping::from(frame);
    let pixel = mapping.from_screen(at)?;
    let action = DesktopAction { x: Some(pixel.x), y: Some(pixel.y), ..DesktopAction::new(kind) };
    // "More" goes as far as before, if that was a single scroll.
    if let (Scrolling::Again { amount: None, is_back }, Some(last)) = (scrolling, last)
        && last.action.kind == Kind::Scroll
    {
        let sign = if is_back { -1.0 } else { 1.0 };
        let again = |delta: Option<f64>| delta.map(|delta| delta * sign);
        let (delta_x, delta_y) = (again(last.action.delta_x), again(last.action.delta_y));
        return Some((way.status(), DesktopAction { delta_x, delta_y, ..action }));
    }
    let share = match (distance, scrolling) {
        (Some(amount), _) => amount.share(),
        (None, Scrolling::On(_)) => SLOW,
        (None, _) => LEAP,
    };
    let (x, y) = way.signs();
    let (across, along) = mapping.scale();
    let delta = |sign: f64, length: f64, scale: f64| (sign != 0.0).then(|| sign * (length * share).max(LEAST).round() / scale);
    let duration_ms = matches!(scrolling, Scrolling::On(_)).then_some(SLOW_MS);
    let (delta_x, delta_y) = (delta(x, area.width, across), delta(y, area.height, along));
    Some((way.status(), DesktopAction { delta_x, delta_y, duration_ms, ..action }))
}

impl Way {
    fn back(self) -> Self {
        match self {
            Self::Up => Self::Down,
            Self::Down => Self::Up,
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }

    /// For [`DesktopAction::delta_x`] and [`DesktopAction::delta_y`].
    fn signs(self) -> (f64, f64) {
        match self {
            Self::Up => (0.0, 1.0),
            Self::Down => (0.0, -1.0),
            Self::Left => (1.0, 0.0),
            Self::Right => (-1.0, 0.0),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Up => "up",
            Self::Down => "down",
            Self::Left => "left",
            Self::Right => "right",
        }
    }

    fn status(self) -> String {
        format!("Scrolling {}", self.name())
    }
}

fn area_at(controls: &Controls, at: Point2D) -> Rect2D {
    controls.scroll_area_at(at).unwrap_or(controls.window)
}

/// What `action` scrolls, in screen points: at least the window, or the display if nothing is known about it.
fn area_of(action: &DesktopAction, frame: &ScreenFrame) -> Rect2D {
    let whole = frame.display.bounds;
    let (Some(at), Some(controls)) = (action.start(), &frame.controls) else { return whole };
    area_at(controls, ImageMapping::from(frame).to_screen(at))
}

/// How far the scroll `action` moved the view between two frames, in pixels of the picture.
pub(super) fn measured(action: &DesktopAction, before: &ScreenFrame, now: &ScreenFrame) -> Movement {
    let is_comparable = action.modifiers.is_empty() && window(before) == window(now) && same_geometry(before, now);
    let (Some(was), Some(is), true) = (&before.shades, &now.shades, is_comparable) else { return Movement::Unsure };
    let Some(area) = ImageMapping::from(before).rect_from_screen(area_of(action, before)) else { return Movement::Unsure };
    let way = way_of(action);
    let axis = if matches!(way, Way::Left | Way::Right) { Axis::Horizontal } else { Axis::Vertical };
    was.movement(is, area, axis, matches!(way, Way::Up | Way::Left))
}

/// What to tell the model about a scroll.
pub(super) fn told(action: &DesktopAction, movement: Movement) -> Option<String> {
    match movement {
        Movement::Still => {
            Some("Nothing moved: this is the end in that direction, or something else than what is at x, y scrolls".into())
        }
        Movement::Moved(by) => Some(format!("The view moved {} by {by:.0} px of the screenshot", way_of(action).name())),
        Movement::Unsure => None,
    }
}

/// The places of what says `text` within `area`. `None` if the application does not tell what it shows.
fn places_of(text: &str, area: Rect2D, frame: &ScreenFrame) -> Option<Vec<Rect2D>> {
    // They are named after what is in them, wherever that is.
    const AROUND: &[&str] = &["application", "dialog", "document frame", "document web", "frame", "page tab", "page tab list"];
    let controls = frame.controls.as_ref()?;
    let shown = |controls: &[Control], within: Rect2D| -> Vec<(String, Rect2D)> {
        let labels = controls.iter().filter(|control| !AROUND.contains(&control.role.as_str()));
        let placed = labels.filter_map(|control| Some((control, control.place?)));
        placed.filter(|(_, place)| within.contains(place.center())).map(|(at, place)| (fold_words(&at.label), place)).collect()
    };
    let mut labels = shown(&controls.named, area);
    if let Some(page) = &controls.page {
        labels.extend(shown(&page.named, Rect2D::new(0.0, 0.0, page.width, page.height)));
    }
    let wanted = format!(" {text} ");
    let says = |label: &str| format!(" {label} ").contains(&wanted);
    (!labels.is_empty()).then(|| labels.into_iter().filter(|(label, _)| says(label)).map(|(_, place)| place).collect())
}

/// Whether what was at `known` is at `place` after the view moved by `shift` on the screen: either it moved along, or it
/// does not scroll. One edge is enough, because some applications cut off what is partly out of view.
fn is_same_place(known: Rect2D, place: Rect2D, shift: Point2D) -> bool {
    let tolerance = [known.width, known.height, place.width, place.height].into_iter().fold(f64::INFINITY, f64::min) / 2.0;
    let is_near = |was: f64, is: f64| (was - is).abs() <= tolerance;
    let (x, y) = (known.x + shift.x, known.y + shift.y);
    let moved_along = (is_near(x, place.x) || is_near(x + known.width, place.x + place.width))
        && (is_near(y, place.y) || is_near(y + known.height, place.y + place.height));
    known == place || moved_along
}

impl Shared {
    /// Scrolls step by step until the text of `action` is in view, or without one until the end.
    pub(super) async fn scroll_to(
        &self,
        action: &DesktopAction,
        frame: &ScreenFrame,
        cancel: &CancellationToken,
    ) -> Result<ActionOutcome, DesktopError> {
        let started = monotonic_ms();
        // Nothing but the view has changed, so the model may go on from there.
        let replan = |detail: String| Ok(ActionOutcome { safe_to_replan: true, ..ActionOutcome::failure(action, detail) });
        let done = |detail: String| Ok(ActionOutcome::success(action, detail));
        let text = action.text.as_deref().map(fold_words).filter(|text| !text.is_empty());
        let shown = action.text.as_deref().unwrap_or_default().trim();
        let area = area_of(action, frame);
        let way = way_of(action);
        let (across, along) = ImageMapping::from(frame).scale();
        // The length of the view, and the screen points for one pixel of the picture, in the direction of the scroll.
        let (length, scale) = if matches!(way, Way::Left | Way::Right) { (area.width, across) } else { (area.height, along) };
        let (x, y) = way.signs();
        // By so many pixels of the picture.
        let deltas = |by: f64| ((x != 0.0).then_some(x * by), (y != 0.0).then_some(y * by));
        let mut step =
            DesktopAction { kind: Kind::Scroll, text: None, duration_ms: None, modifiers: Vec::new(), ..action.clone() };
        // What says so before anything moved is no news: the model did not mean it, or it does not scroll.
        let mut known = match &text {
            Some(text) => match places_of(text, area, frame) {
                Some(places) => places,
                None => return replan("This window does not tell its text. Use scroll and look for yourself each time".into()),
            },
            None => Vec::new(),
        };
        let views = if text.is_some() { FIRST_STEP } else { LEAP };
        // Only a slow scroll says how far each step goes.
        if text.is_some() || action.duration_ms.is_none() {
            (step.delta_x, step.delta_y) = deltas(length * views / scale);
        }
        let usual_ms = if text.is_some() { SEARCH_MS } else { LEAP_MS };
        let limit_ms = action.duration_ms.unwrap_or(usual_ms).clamp(1, SLOW_MS) as f64;
        let (mut now, mut still, mut gain) = (frame.clone(), 0, 1.0_f64);
        while monotonic_ms() - started < limit_ms {
            let sent = self.desktop.execute(&step, &now, cancel).await?;
            if !sent.succeeded {
                return Ok(ActionOutcome { kind: action.kind, ..sent });
            }
            if cancel.run_until_cancelled(tokio::time::sleep(self.config.settle)).await.is_none() {
                return Err(DesktopError::Cancelled);
            }
            let Some(next) = cancel.run_until_cancelled(self.screen.fresh_frame()).await else {
                return Err(DesktopError::Cancelled);
            };
            let next = match next {
                Ok(next) => next,
                Err(error) => return replan(format!("Stopped, because the screen could not be seen: {error}")),
            };
            if window(&next) != window(&now) {
                return replan("Stopped, because another window came to the front".into());
            }
            let movement = match measured(&step, &now, &next) {
                Movement::Unsure if next.shades.is_none() && is_unchanged(&now, &next, 0) => Movement::Still,
                movement => movement,
            };
            if let Some(text) = &text {
                let shift = match movement {
                    Movement::Moved(by) => Point2D::new(x * by * scale, y * by * scale),
                    Movement::Still | Movement::Unsure => Point2D::new(0.0, 0.0),
                };
                match places_of(text, area, &next) {
                    Some(places)
                        if places.iter().any(|place| !known.iter().any(|known| is_same_place(*known, *place, shift))) =>
                    {
                        return done(format!("“{shown}” is in view now"));
                    }
                    Some(places) => known = places,
                    None => return replan("Stopped, because the window no longer told its text. Look for yourself".into()),
                }
            }
            still = if movement == Movement::Still { still + 1 } else { 0 };
            if still >= STILL {
                return match text {
                    Some(_) => replan(format!("Reached the end without “{shown}” in any text that this window tells")),
                    None => done("Reached the end".into()),
                };
            }
            if let (Some(_), Movement::Moved(by)) = (&text, movement) {
                let asked = step.delta_x.or(step.delta_y).unwrap_or_default().abs();
                gain = gain.max(by / asked);
                (step.delta_x, step.delta_y) = deltas(length * STEP / scale / gain);
            }
            now = next;
        }
        match text {
            Some(_) => replan(format!("Did not see “{shown}” in {:.0} s of scrolling", limit_ms / 1_000.0)),
            None => done(format!("Scrolled for {:.0} s. Nothing tells whether that is the end", limit_ms / 1_000.0)),
        }
    }
}
