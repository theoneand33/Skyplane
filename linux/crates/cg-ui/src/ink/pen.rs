//! Turns an annotation into strokes that look drawn by hand.

use crate::placement::Rect;
use cg_core::coordinates::ImageMapping;
use cg_core::models::{AnnotationKind, Point2D, ScreenAnnotation};
use rune::{Color, Path};

/// Cloudglide's ink, for annotations without a colour of their own.
const INK: Color = Color { r: 0.930, g: 0.694, b: 0.156, a: 1.0 };
/// Ink stays this far from the edges of the screen.
const EDGE: f32 = 3.0;
const SMALLEST: f32 = 16.0;

pub struct Stroke {
    pub path: Path,
    /// How long the pen needs for it.
    pub seconds: f64,
}

pub struct Drawing {
    pub strokes: Vec<Stroke>,
    pub ink: Color,
    /// What it marks.
    pub target: Rect,
}

/// `None` if the annotation lacks what its kind needs.
pub fn draw(item: &ScreenAnnotation, mapping: &ImageMapping, size: (f32, f32)) -> Option<Drawing> {
    let page = Page(size);
    let local = |point: Point2D| {
        let point = mapping.to_display(point);
        page.clamp([point.x as f32, point.y as f32])
    };
    let is_real = |point: &Point2D| point.x.is_finite() && point.y.is_finite();
    let rect = item.rect.map(|rect| mapping.rect_to_display(rect)).map(|rect| Rect {
        x: rect.x as f32,
        y: rect.y as f32,
        w: rect.width as f32,
        h: rect.height as f32,
    });
    let rect = rect.filter(|rect| [rect.x, rect.y, rect.w, rect.h].iter().all(|value| value.is_finite()));
    let point = item.point.filter(is_real).map(local);
    let end = item.to_point.filter(is_real).map(local);
    let (strokes, target) = match item.kind {
        AnnotationKind::HighlightBox | AnnotationKind::TargetRing => {
            let around = |[x, y]: [f32; 2]| Rect { x: x - 29.0, y: y - 22.0, w: 58.0, h: 44.0 };
            let marked = rect.or_else(|| point.map(around))?;
            let is_ring = item.kind == AnnotationKind::TargetRing;
            let beside = if is_ring { 7.0 } else { 5.0 };
            let target =
                page.fit(Rect { x: marked.x - beside, y: marked.y - 6.0, w: marked.w + 2.0 * beside, h: marked.h + 12.0 });
            let path = if is_ring { ring(target) } else { frame(target) };
            (vec![stroke(path, 0.34 + (target.w + target.h) / 950.0, 0.78)], target)
        }
        AnnotationKind::Underline => {
            let (from, to) = match (rect, point, end) {
                (Some(rect), ..) => {
                    (page.clamp([rect.x - 2.0, rect.bottom() + 3.0]), page.clamp([rect.right() + 2.0, rect.bottom() + 3.0]))
                }
                (None, Some(from), Some(to)) => (from, to),
                _ => return None,
            };
            let length = distance(from, to);
            if length <= 0.0 {
                return None;
            }
            let path = Path::new().move_to(from).quad_to(page.clamp(bent(from, to, (length * 0.035).min(3.0))), to);
            let line = bounds(&path)?;
            (vec![stroke(path, 0.18 + length / 1050.0, 0.55)], rect.map_or(line, |rect| union(line, rect)))
        }
        AnnotationKind::Freehand => {
            let single = item.points.iter().cloned();
            let lines = item.strokes.clone().filter(|strokes| !strokes.is_empty()).unwrap_or_else(|| single.collect());
            let strokes: Vec<_> = lines
                .iter()
                .filter_map(|line| freehand(&line.iter().copied().filter(is_real).map(local).collect::<Vec<_>>(), page))
                .collect();
            let target = strokes.iter().filter_map(|stroke| bounds(&stroke.path)).reduce(union)?;
            (strokes, target)
        }
        AnnotationKind::Arrow => {
            let (mut from, to) = (point?, end?);
            // Even a very short arrow needs a head that can be read.
            if distance(from, to) < 18.0 {
                let toward_middle = |value: f32, length: f32, by: f32| if value > length / 2.0 { -by } else { by };
                from = page.clamp([to[0] + toward_middle(to[0], size.0, 48.0), to[1] + toward_middle(to[1], size.1, 28.0)]);
            }
            let length = distance(from, to).max(1.0);
            let control = page.clamp(bent(from, to, (length * 0.14).min(30.0)));
            let shaft = Path::new().move_to(from).quad_to(control, to);
            let head = arrow_head(control, to, (length * 0.27).clamp(8.0, 18.0), page);
            let target = union(bounds(&shaft)?, bounds(&head)?);
            (vec![stroke(shaft, 0.2 + length / 1100.0, 0.6), Stroke { path: head, seconds: 0.15 }], target)
        }
        AnnotationKind::Callout => {
            label(item)?;
            let at = point.or_else(|| rect.map(|rect| page.clamp(rect.middle())))?;
            (Vec::new(), rect.unwrap_or(Rect { x: at[0], y: at[1], w: 0.0, h: 0.0 }))
        }
    };
    Some(Drawing { strokes, ink: color(&item.color_hex), target })
}

pub fn label(item: &ScreenAnnotation) -> Option<&str> {
    item.label.as_deref().map(str::trim).filter(|label| !label.is_empty())
}

fn color(hex: &str) -> Color {
    let hex = hex.trim();
    let is_hex = hex.starts_with('#') && hex[1..].bytes().all(|digit| digit.is_ascii_hexdigit());
    match (is_hex, hex.len()) {
        (true, 7) => rune::hex(hex).unwrap_or(INK),
        (true, 9) => {
            let alpha = u8::from_str_radix(&hex[7..], 16).unwrap_or(u8::MAX);
            rune::hex(&hex[..7]).unwrap_or(INK).alpha(f32::from(alpha) / 255.0)
        }
        _ => INK,
    }
}

/// The part of the screen that ink may cover.
#[derive(Clone, Copy)]
struct Page((f32, f32));

impl Page {
    fn clamp(self, [x, y]: [f32; 2]) -> [f32; 2] {
        let (w, h) = self.0;
        [x.min(w - EDGE).max(EDGE), y.min(h - EDGE).max(EDGE)]
    }

    fn fit(self, rect: Rect) -> Rect {
        let (width, height) = (self.0.0 - 2.0 * EDGE, self.0.1 - 2.0 * EDGE);
        let (w, h) = (rect.w.max(SMALLEST).min(width), rect.h.max(SMALLEST).min(height));
        let [x, y] = rect.middle();
        Rect { x: (x - w / 2.0).min(EDGE + width - w).max(EDGE), y: (y - h / 2.0).min(EDGE + height - h).max(EDGE), w, h }
    }
}

fn stroke(path: Path, seconds: f32, longest: f32) -> Stroke {
    Stroke { path, seconds: f64::from(seconds.min(longest)) }
}

fn distance(a: [f32; 2], b: [f32; 2]) -> f32 {
    (b[0] - a[0]).hypot(b[1] - a[1])
}

/// The point that bends the line between two others by `bend`.
fn bent(from: [f32; 2], to: [f32; 2], bend: f32) -> [f32; 2] {
    let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
    let bend = bend / dx.hypot(dy).max(1.0);
    [from[0] + dx * 0.48 + dy * bend, from[1] + dy * 0.48 - dx * bend]
}

fn bounds(path: &Path) -> Option<Rect> {
    path.bounds().map(|[x, y, w, h]| Rect { x, y, w, h })
}

fn union(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    Rect { x, y, w: a.right().max(b.right()) - x, h: a.bottom().max(b.bottom()) - y }
}

/// A smooth line through the points.
fn freehand(points: &[[f32; 2]], page: Page) -> Option<Stroke> {
    let mut path = Path::new().move_to(*points.first()?);
    let mut length = 0.0;
    for at in 1..points.len() {
        let (a, b) = (points[at.saturating_sub(2)], points[at - 1]);
        let (c, d) = (points[at], points[(at + 1).min(points.len() - 1)]);
        length += distance(b, c);
        let first = [b[0] + (c[0] - a[0]) / 6.0, b[1] + (c[1] - a[1]) / 6.0];
        let last = [c[0] - (d[0] - b[0]) / 6.0, c[1] - (d[1] - b[1]) / 6.0];
        path = path.cubic_to(page.clamp(first), page.clamp(last), c);
    }
    (length > 0.0).then(|| stroke(path, 0.14 + length / 950.0, 0.95))
}

fn arrow_head(control: [f32; 2], tip: [f32; 2], wing: f32, page: Page) -> Path {
    let angle = (tip[1] - control[1]).atan2(tip[0] - control[0]);
    let feather =
        |side: f32, length: f32| page.clamp([tip[0] - length * (angle + side).cos(), tip[1] - length * (angle + side).sin()]);
    Path::new()
        .move_to(feather(0.5, wing))
        .quad_to(feather(0.4, wing * 0.5), tip)
        .quad_to(feather(-0.38, wing * 0.49), feather(-0.46, wing * 0.94))
}

/// A loose box with uneven corners, whose end runs a little past its start.
fn frame(target: Rect) -> Path {
    let Rect { w, h, .. } = target;
    let r = (w * 0.24).min(h * 0.38).min(21.0);
    let drift = (r * 0.16).min(2.5);
    let p = |x: f32, y: f32| [target.x + x, target.y + y];
    Path::new()
        .move_to(p(w * 0.37, drift))
        .quad_to(p(w * 0.22, 0.0), p(r, drift))
        .cubic_to(p(r * 0.28, drift), p(drift, r * 0.32), p(drift, r))
        .quad_to(p(drift * 0.48, h * 0.58), p(drift, h - r))
        .quad_to(p(drift, h), p(r, h - drift))
        .cubic_to(p(w * 0.42, h), p(w * 0.64, h - drift * 2.0), p(w - r, h - drift))
        .quad_to(p(w - drift, h - drift), p(w - drift, h - r))
        .quad_to(p(w - drift * 0.35, h * 0.43), p(w - drift, r))
        .quad_to(p(w - drift, drift), p(w - r, drift))
        .cubic_to(p(w * 0.62, 0.0), p(w * 0.48, drift * 0.5), p(w * 0.29, drift * 1.6))
}

/// Four unequal quarters and a slight tilt, closed with a short overrun.
fn ring(target: Rect) -> Path {
    let unit = |scale: [f32; 2], shift: [f32; 2]| {
        let tilt = (target.h * 0.56 * 0.13).min(5.0) / (target.h * 0.56).max(1.0);
        let p = move |x: f32, y: f32| [shift[0] + x * scale[0], shift[1] - (y + x * tilt) * scale[1]];
        Path::new()
            .move_to(p(0.53, 0.88))
            .cubic_to(p(-0.05, 1.16), p(-1.03, 0.78), p(-1.0, -0.02))
            .cubic_to(p(-0.98, -0.75), p(-0.59, -1.06), p(0.11, -0.98))
            .cubic_to(p(0.66, -0.94), p(1.05, -0.54), p(1.0, 0.08))
            .cubic_to(p(0.95, 0.92), p(0.32, 1.02), p(-0.12, 0.89))
    };
    let Some(extent) = bounds(&unit([1.0, 1.0], [0.0, 0.0])) else { return Path::new() };
    let scale = [target.w / extent.w, target.h / extent.h];
    unit(scale, [target.x - extent.x * scale[0], target.y - extent.y * scale[1]])
}
