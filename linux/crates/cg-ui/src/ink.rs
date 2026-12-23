//! What Cloudglide draws on one screen: strokes around what it talks about, answers beside them,
//! and where it points and clicks. Clicks go through all of it.

mod pen;
mod place;

use crate::look::{self, white};
use crate::mark;
use crate::placement::Rect;
use cg_core::coordinates::ImageMapping;
use cg_core::models::ScreenAnnotation;
use pen::{Drawing, Stroke, draw, label};
use place::{Around, place};
use rune::tok::TextStyle;
use rune::{Color, Cx, El, LineCap, Path, Shape, Tx, canvas, el, text};
use std::time::Duration;

const MOST_DRAWINGS: usize = 80;
/// The pen lifts for this long between two strokes.
const LIFT: f64 = 0.08;
const LINE: f32 = 2.15;
/// Cards stay this far from the edges.
const EDGE: f32 = 12.0;
const FADE_IN: f64 = 0.15;
const FADE_OUT: f64 = 0.2;
const POINTING: f64 = 1.6;
const RIPPLE: f64 = 0.25;

pub struct Ink {
    /// Told whether there is something to see.
    window: Option<Box<dyn Fn(bool) + Send>>,
    is_shown: bool,
    size: (f32, f32),
    /// The part of the screen without panels, and where the bar is in it.
    free: (f32, f32),
    bar: Option<Rect>,
    /// How much larger than usual the user reads text.
    zoom: f32,
    now: f64,

    /// The ids of the annotations that are drawn, to add only what is new.
    drawn: Vec<String>,
    lines: Vec<Line>,
    reduced: bool,
    targets: Vec<Rect>,
    drawings_until: f64,
    captions: Vec<Card>,
    answer: Option<Card>,
    pointer: Option<Pointer>,
    ripples: Vec<Ripple>,
    next_ripple: u64,
}

struct Line {
    complete: bool,
    path: Path,
    ink: Color,
    starts: f64,
    seconds: f64,
}

struct Card {
    initial: f32,
    created: f64,
    text: String,
    place: Rect,
    look: CardLook,
    zoom: f32,
    from: f64,
    until: f64,
}

#[derive(Clone, Copy, PartialEq)]
enum CardLook {
    Answer,
    /// What is happening at the pointer.
    Activity,
    /// Belongs to a drawing in this colour.
    Caption(Color),
}

struct Pointer {
    at: [f32; 2],
    from: f64,
    until: f64,
    activity: Option<Card>,
    initial: f32,
}

struct Ripple {
    at: [f32; 2],
    started: f64,
    id: u64,
}

impl Ink {
    /// For a screen of `size` points.
    pub fn new(size: (f32, f32)) -> Self {
        Self {
            window: None,
            is_shown: false,
            size,
            free: size,
            bar: None,
            zoom: 1.0,
            now: 0.0,
            drawn: Vec::new(),
            lines: Vec::new(),
            reduced: false,
            targets: Vec::new(),
            drawings_until: 0.0,
            captions: Vec::new(),
            answer: None,
            pointer: None,
            ripples: vec![],
            next_ripple: 0,
        }
    }

    /// `window` gets shown and hidden by [`Ink::poll`], which therefore has to follow every change.
    pub fn attach(&mut self, window: impl Fn(bool) + Send + 'static) {
        self.window = Some(Box::new(window));
    }

    /// The window is gone, for example with its screen. Showing it makes a new one.
    pub fn restore(&mut self) {
        if self.is_shown
            && let Some(window) = &self.window
        {
            window(true);
        }
    }

    /// New cards stay in the `free` part of the screen and off the bar.
    pub fn keep_clear(&mut self, free: (f32, f32), bar: Option<Rect>) {
        self.free = free;
        self.bar = bar;
    }

    /// New cards have text that is larger by `zoom`.
    pub fn enlarge(&mut self, zoom: f32) {
        self.zoom = zoom;
    }

    pub fn is_empty(&self) -> bool {
        self.targets.is_empty() && self.answer.is_none() && self.pointer.is_none() && self.ripples.is_empty()
    }

    pub fn clear(&mut self) {
        self.clear_drawings();
        self.answer = None;
        self.pointer = None;
        self.ripples.clear();
    }

    fn clear_drawings(&mut self) {
        self.drawn.clear();
        self.lines.clear();
        self.targets.clear();
        self.captions.clear();
    }

    /// Shows these annotations in place of the ones before. Ones that only add to those before are
    /// drawn after them.
    pub fn draw(&mut self, items: &[ScreenAnnotation], mapping: &ImageMapping, now: f64) {
        self.now = now;
        let items = &items[..items.len().min(MOST_DRAWINGS)];
        let ids: Vec<_> = items.iter().map(|item| item.id.clone()).collect();
        let is_more = !self.drawn.is_empty() && ids.starts_with(&self.drawn);
        if !is_more {
            self.clear_drawings();
        }
        let new = &items[self.drawn.len()..];
        self.drawn = ids;
        if new.is_empty() {
            return;
        }
        let mut labels = Vec::new();
        for item in new {
            let Some(Drawing { strokes, ink, target }) = draw(item, mapping, self.size) else { continue };
            for Stroke { path, seconds } in strokes {
                self.lines.push(Line { complete: self.reduced, path, ink, starts: self.pen_is_free(), seconds });
            }
            self.targets.push(target);
            if let Some(label) = label(item) {
                let is_callout = item.kind == cg_core::models::AnnotationKind::Callout;
                labels.push((label, target, ink, is_callout, self.pen_is_free()));
            }
        }
        let Some(&last) = self.targets.last() else { return };
        self.pointer = None;
        self.ripples.clear();
        self.drawings_until = self.reading_time(items);
        if let Some(answer) = self.answer.take() {
            // The answer is about the new drawing now.
            let place = self.place((answer.place.w, answer.place.h), last, 17.0);
            self.answer = Some(Card { place, ..answer });
            return;
        }
        for (label, target, ink, is_callout, from) in labels {
            // A single drawing needs no name: the answer comes next to it.
            let is_shown = self.captions.iter().any(|caption| caption.text == label);
            if (is_callout || self.targets.len() > 1) && !is_shown {
                let caption = self.card(label, CardLook::Caption(ink), 242.0, 140.0, target, 14.0);
                self.captions.push(Card { from: if self.reduced { self.now } else { from }, ..caption });
            }
        }
    }

    /// Marks a place where something happens, and says what.
    pub fn point(&mut self, at: [f32; 2], label: &str, now: f64) {
        self.now = now;
        let initial = self.pointer.take().map_or(0.0, |p| visible(now, p.from, p.until, p.initial));
        let target = Rect { x: at[0], y: at[1], w: 0.0, h: 0.0 };
        let label = label.trim();
        let has_label = self.answer.is_none() && !label.is_empty();
        let activity = has_label.then(|| self.card(label, CardLook::Activity, 248.0, 76.0, target, 28.0));
        self.pointer = Some(Pointer { at, from: now, until: now + POINTING, activity, initial });
    }

    /// Shows a click where it pointed last.
    pub fn click(&mut self, now: f64) {
        self.now = now;
        if let Some(pointer) = &mut self.pointer {
            self.ripples.push(Ripple { at: pointer.at, started: now, id: self.next_ripple });
            self.next_ripple = self.next_ripple.wrapping_add(1);
            pointer.until = now + POINTING;
        }
    }

    pub fn say(&mut self, text: &str, now: f64) {
        self.now = now;
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        let initial = self.answer.take().map_or(0.0, |a| visible(now, a.from, a.until, a.initial));
        self.captions.clear();
        self.ripples.clear();
        let pointed = self.pointer.take().map(|pointer| pointer.at);
        // Without anything on the screen to be about, it appears above the bar.
        let bar = self.bar.map_or([self.free.0 / 2.0, self.free.1], |bar| [bar.middle()[0], bar.y]);
        let [x, y] = pointed.unwrap_or(bar);
        let (target, gap) = match self.targets.last() {
            Some(&target) => (target, 17.0),
            None => (Rect { x, y, w: 0.0, h: 0.0 }, 30.0),
        };
        let mut answer = self.card(text, CardLook::Answer, 354.0, 520.0, target, gap);
        answer.initial = initial;
        answer.until = now + reading_time(text);
        if !self.targets.is_empty() {
            self.drawings_until = (answer.until + 0.4).max(self.pen_is_free() + 4.5);
        }
        self.answer = Some(answer);
    }

    /// Removes what has been shown long enough. Returns whether the picture changes, and asks for the
    /// next moment at which it does.
    pub fn poll(&mut self, now: f64, tx: &mut Tx) -> bool {
        self.now = now;
        if now >= self.drawings_until + FADE_OUT {
            self.clear_drawings();
        }
        self.answer.take_if(|answer| now >= answer.until + FADE_OUT);
        self.ripples.retain(|r| now < r.started + RIPPLE);
        self.pointer.take_if(|pointer| now >= pointer.until + FADE_OUT);
        if let Some(next) = self.next_change() {
            tx.wake_after(Duration::from_secs_f64((next - now).max(look::FRAME.as_secs_f64())));
        }
        let is_shown = !self.is_empty();
        let was_shown = std::mem::replace(&mut self.is_shown, is_shown);
        if is_shown != was_shown
            && let Some(window) = &self.window
        {
            window(is_shown);
        }
        is_shown || was_shown
    }

    /// When the picture changes next. While something moves, that is now.
    fn next_change(&self) -> Option<f64> {
        let mut spans = Vec::new();
        for line in self.lines.iter().filter(|line| !line.complete) {
            spans.push((line.starts, line.lifted_at()));
        }
        if !self.targets.is_empty() {
            spans.push((self.drawings_until, self.drawings_until + FADE_OUT));
        }
        spans.extend(self.captions.iter().map(|card| (card.from, card.from + FADE_IN)));
        if let Some(answer) = &self.answer {
            spans.extend([(answer.from, answer.from + FADE_IN), (answer.until, answer.until + FADE_OUT)]);
        }
        if let Some(pointer) = &self.pointer {
            spans.extend([(pointer.from, pointer.from + FADE_IN), (pointer.until, pointer.until + FADE_OUT)]);
        }
        spans.extend(self.ripples.iter().map(|r| (r.started, r.started + RIPPLE)));
        let next = spans.into_iter().filter(|(_, end)| *end > self.now).map(|(start, _)| start.max(self.now));
        next.min_by(f64::total_cmp)
    }

    /// When the pen has finished what it has to draw.
    fn pen_is_free(&self) -> f64 {
        // Keep the original reading deadline in reduced motion, but let new strokes
        // start immediately when motion returns.
        self.lines
            .last()
            .filter(|line| self.reduced || !line.complete)
            .map_or(self.now, |line| (line.starts + line.seconds + LIFT).max(self.now))
    }

    /// Until when these drawings can be seen: long enough to be read, and never gone while the pen
    /// still moves.
    fn reading_time(&self, items: &[ScreenAnnotation]) -> f64 {
        let letters: usize = items.iter().filter_map(label).map(|label| label.chars().count()).sum();
        let more = (items.len().saturating_sub(1)).min(6) as f64;
        let read = 6.5 + more * 1.2 + letters as f64 / 28.0;
        let asked = items.iter().map(|item| item.ttl_seconds).filter(|ttl| ttl.is_finite()).fold(0.0, f64::max);
        (self.now + read.max(asked).min(14.0)).max(self.pen_is_free() + 5.0)
    }

    fn card(&self, content: &str, look: CardLook, w: f32, h: f32, target: Rect, gap: f32) -> Card {
        let (area, zoom) = (self.card_area(), self.zoom);
        let (w, h) = (w * zoom, h * zoom);
        let [left, right, y] = look.padding(zoom);
        let widest = w.min(area.w) - left - right;
        let (w, needed) = rune::text::measure(content, &[], look.style(zoom), Some(widest));
        let size = (w.min(widest).ceil() + left + right, needed.min(h.min(area.h) - 2.0 * y).ceil() + 2.0 * y);
        let place = self.place(size, target, gap);
        Card {
            initial: 0.0,
            created: self.now,
            text: content.to_owned(),
            place,
            look,
            zoom,
            from: self.now,
            until: f64::INFINITY,
        }
    }

    fn card_area(&self) -> Rect {
        Rect { x: EDGE, y: EDGE, w: self.free.0 - 2.0 * EDGE, h: self.free.1 - 2.0 * EDGE }
    }

    fn place(&self, size: (f32, f32), target: Rect, gap: f32) -> Rect {
        let cards = self.captions.iter().chain(&self.answer).map(|card| card.place);
        let others: Vec<_> = cards.chain(self.targets.iter().copied()).collect();
        place(size, target, gap, &Around { area: self.card_area(), bar: self.bar, others: &others })
    }
}

/// How long an answer stays: a glance for a few words, up to a minute for a long explanation. After that
/// the text field of the bar still has it.
fn reading_time(text: &str) -> f64 {
    let letters = text.chars().count();
    if letters <= 28 && text.split_whitespace().count() <= 4 {
        return 3.8;
    }
    (2.4 + letters as f64 / 14.0).clamp(5.0, 60.0)
}

impl CardLook {
    fn style(self, zoom: f32) -> TextStyle {
        let size = if self == Self::Answer { 13.0 } else { 12.0 } * zoom;
        TextStyle { line_height: (size * 1.25_f32).ceil(), ..look::style(size, 500.0) }
    }

    /// On the left, on the right, and above and below the text.
    fn padding(self, zoom: f32) -> [f32; 3] {
        let padding: [f32; 3] = match self {
            Self::Answer => [33.0, 13.0, 9.0],
            Self::Activity => [33.0, 11.0, 7.0],
            Self::Caption(_) => [21.0, 11.0, 7.0],
        };
        padding.map(|space| space * zoom)
    }
}

/// How visible something is that is shown from one moment to another.
fn visible(now: f64, from: f64, until: f64, initial: f32) -> f32 {
    let progress = look::EASE_OUT.eval(((now - from) / FADE_IN).clamp(0.0, 1.0) as f32);
    let exit = (1.0 - (now - until) / FADE_OUT).clamp(0.0, 1.0) as f32;
    (initial + (1.0 - initial) * progress).min(exit)
}

pub fn view(ink: &Ink, cx: &mut Cx<Ink>) -> El {
    let is_still = cx.is_reduced_motion();
    let fading = visible(ink.now, f64::NEG_INFINITY, ink.drawings_until, 0.0);
    let strokes = ink.lines.iter().enumerate().filter(|(_, line)| is_still || line.complete || line.starts <= ink.now);
    let strokes = strokes.flat_map(|(at, line)| {
        let finished = is_still || line.complete || ink.now >= line.lifted_at();
        let share = (!finished).then(|| ((ink.now - line.starts) / line.seconds).min(1.0) as f32);
        let shadow = full(line.shadow(share)).absolute(0.0, 0.6).key(format!("shadow-{at}"));
        let line = full(line.shape(share)).key(format!("line-{at}"));
        [shadow.opacity(fading), line.opacity(fading)]
    });
    let captions = ink.captions.iter().filter_map(|card| {
        let from = if is_still { card.created } else { card.from };
        (from <= ink.now).then(|| card.view().opacity(visible(ink.now, from, ink.drawings_until, 0.0)))
    });
    let preference = el()
        .key(if is_still { "motion-off" } else { "motion-on" })
        .size(0.0, 0.0)
        .a11y_hidden()
        .transition(rune::Transition::none())
        .on_mount(move |ink: &mut Ink, tx| {
            if ink.reduced != is_still {
                ink.reduced = is_still;
                // Once revealed, old strokes and captions stay complete when motion returns.
                if is_still {
                    for line in &mut ink.lines {
                        line.complete = true;
                    }
                    for card in &mut ink.captions {
                        card.from = card.created;
                    }
                }
                ink.poll(ink.now, tx);
            }
        });
    let mut root = el().w_full().h_full().child(preference).children(strokes).children(captions);
    if let Some(pointer) = &ink.pointer {
        let shown = visible(ink.now, pointer.from, pointer.until, pointer.initial);
        root = root.child(full(circle(Shape::new(), pointer.at, 9.0, 1.0)).key("pointer").opacity(shown));
        // An activity and a caption can have the same label. Keep their keys local.
        if let Some(activity) = &pointer.activity {
            root = root.child(
                el().key("pointer-activity")
                    .absolute(0.0, 0.0)
                    .w_full()
                    .h_full()
                    .transition(rune::Transition::none())
                    .child(activity.view().transition(rune::Transition::none()).opacity(shown)),
            );
        }
    }
    root = root.children(
        ink.ripples
            .iter()
            .map(|r| full(r.shape(ink.now, is_still)).key(format!("ripple-{}", r.id)).transition(rune::Transition::none())),
    );
    root.children(ink.answer.as_ref().map(|card| card.view().opacity(visible(ink.now, card.from, card.until, card.initial))))
}

/// A picture in the coordinates of the screen.
fn full(shape: Shape) -> El {
    canvas(shape).absolute(0.0, 0.0).w_full().h_full().a11y_hidden()
}

impl Line {
    fn lifted_at(&self) -> f64 {
        self.starts + self.seconds + 0.1
    }

    fn shadow(&self, share: Option<f32>) -> Shape {
        let shadow = Shape::new().stroke_path(&self.path, LINE + 1.8, LineCap::Round, look::BLACK.alpha(0.36));
        match share {
            Some(t) => shadow.drawn(t),
            None => shadow,
        }
    }

    /// The first `share` of the line, and the pen while it draws.
    fn shape(&self, share: Option<f32>) -> Shape {
        let drawn = Shape::new().stroke_path(&self.path, LINE, LineCap::Round, self.ink);
        let Some(share) = share else { return drawn };
        let drawn = drawn.drawn(share);
        match self.path.sample_at(self.path.length() * share) {
            Some(tip) if share > 0.0 => pen(drawn, tip.point, self.ink),
            _ => drawn,
        }
    }
}

/// The pen that draws, its tip at `tip`.
fn pen(shape: Shape, tip: [f32; 2], ink: Color) -> Shape {
    const LEAN: f32 = 0.68;
    let p = |x: f32, y: f32| [tip[0] + x, tip[1] - y];
    let body = Path::new()
        .move_to(tip)
        .line_to(p(-3.35, 7.0))
        .line_to(p(-3.35, 25.0))
        .quad_to(p(0.0, 28.0), p(3.35, 25.0))
        .line_to(p(3.35, 7.0))
        .close()
        .rotated(LEAN, tip);
    let nib = Path::new().move_to(tip).line_to(p(-2.7, 6.6)).line_to(p(2.7, 6.6)).close().rotated(LEAN, tip);
    shape
        .stroke_path(&body, 3.4, LineCap::Round, look::BLACK.alpha(0.3))
        .fill_path(&body, look::PANEL)
        .stroke_path(&body, 1.15, LineCap::Round, white(1.0))
        .fill_path(&nib, ink)
}

impl Ripple {
    fn shape(&self, now: f64, is_still: bool) -> Shape {
        let t = ((now - self.started) / RIPPLE) as f32;
        let eased = 1.0 - (1.0 - t) * (1.0 - t);
        let radius = if is_still { 10.0 } else { 21.0 * (0.28 + 0.72 * eased) };
        circle(Shape::new(), self.at, radius, 0.94 * (1.0 - eased))
    }
}

fn circle(shape: Shape, at: [f32; 2], radius: f32, alpha: f32) -> Shape {
    let ring = Path::arc(at, radius, 0.0, std::f32::consts::TAU);
    shape.stroke_path(&ring, 3.2, LineCap::Round, look::BLACK.alpha(0.4 * alpha)).stroke_path(
        &ring,
        1.5,
        LineCap::Round,
        white(alpha),
    )
}

impl Card {
    fn view(&self) -> El {
        let [left, right, y] = self.look.padding(self.zoom);
        let style = self.look.style(self.zoom);
        let z = self.zoom;
        let first_line = y + style.line_height / 2.0;
        let sign = match self.look {
            CardLook::Caption(ink) => {
                el().absolute(11.0 * z, first_line - 4.0 * z).size(2.5 * z, 8.0 * z).radius(1.25 * z).fill(ink)
            }
            _ => canvas(mark::still(14.0 * z, white(0.8))).absolute(11.0 * z, first_line - 7.0 * z).size(14.0 * z, 14.0 * z),
        };
        let lines = ((self.place.h - 2.0 * y) / style.line_height).floor().max(1.0) as usize;
        let content = text(self.text.clone()).font(style).color(white(0.97)).wrap().max_lines(lines);
        let card = |radius: f32| look::card(radius.min(self.place.h / 2.0));
        let (card, content) = if self.look == CardLook::Answer {
            (
                card(15.0).key("cloudglide-answer").motion(rune::Spring::NONE),
                content.key("answer-text").transition(rune::Transition::none()),
            )
        } else {
            (card(12.0).key(self.text.clone()), content)
        };
        card.role("status")
            .label(self.text.clone())
            .absolute(self.place.x, self.place.y)
            .size(self.place.w, self.place.h)
            .child(sign.a11y_hidden())
            .child(content.absolute(left, y).w(self.place.w - left - right + 1.0))
    }
}
