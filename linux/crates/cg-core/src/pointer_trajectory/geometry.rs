//! Quadratic curves and exact tests against the union of the display rectangles.

use crate::models::{Point2D, Rect2D};

/// Distance the path prefers to keep from the outer edge of the displays.
pub(super) const EDGE_MARGIN: f64 = 12.0;
const EPS: f64 = 1e-9;

/// A quadratic Bezier curve.
#[derive(Debug, Clone, Copy)]
pub(super) struct Curve {
    pub from: Point2D,
    pub control: Point2D,
    pub to: Point2D,
}

impl Curve {
    pub fn line(from: Point2D, to: Point2D) -> Self {
        Self { from, control: Point2D::new(0.5 * (from.x + to.x), 0.5 * (from.y + to.y)), to }
    }

    pub fn at(&self, s: f64) -> Point2D {
        let axis = |a: f64, b: f64, c: f64| lerp(lerp(a, b, s), lerp(b, c, s), s);
        Point2D::new(axis(self.from.x, self.control.x, self.to.x), axis(self.from.y, self.control.y, self.to.y))
    }

    /// Arc length by 8-point Gauss-Legendre quadrature.
    pub fn length(&self) -> f64 {
        const NODES: [(f64, f64); 4] = [
            (0.019855071751231884, 0.05061426814518813),
            (0.10166676129318663, 0.11119051722668723),
            (0.2372337950418355, 0.15685332293894364),
            (0.4082826787521751, 0.181341891689181),
        ];
        let (p0, p1, p2) = (self.from, self.control, self.to);
        let (ax, ay) = (2.0 * (p1.x - p0.x), 2.0 * (p1.y - p0.y));
        let (bx, by) = (2.0 * (p2.x - 2.0 * p1.x + p0.x), 2.0 * (p2.y - 2.0 * p1.y + p0.y));
        let speed = |s: f64| (ax + bx * s).hypot(ay + by * s);
        // The rule is symmetric around the middle of the curve.
        NODES.iter().map(|(node, weight)| weight * (speed(*node) + speed(1.0 - node))).sum()
    }

    fn bounds(&self) -> Rect2D {
        let axis = |a: f64, b: f64, c: f64, value: fn(Point2D) -> f64| {
            let (mut low, mut high) = (a.min(c), a.max(c));
            let denominator = a - 2.0 * b + c;
            if denominator.abs() > 1e-12 {
                let t = (a - b) / denominator;
                if t > 0.0 && t < 1.0 {
                    let extreme = value(self.at(t));
                    (low, high) = (low.min(extreme), high.max(extreme));
                }
            }
            (low, high)
        };
        let (x0, x1) = axis(self.from.x, self.control.x, self.to.x, |p| p.x);
        let (y0, y1) = axis(self.from.y, self.control.y, self.to.y, |p| p.y);
        Rect2D::new(x0, y0, x1 - x0, y1 - y0)
    }

    fn halves(&self) -> (Self, Self) {
        let middle = |a: Point2D, b: Point2D| Point2D::new(0.5 * (a.x + b.x), 0.5 * (a.y + b.y));
        let a = middle(self.from, self.control);
        let b = middle(self.control, self.to);
        let m = middle(a, b);
        (Self { from: self.from, control: a, to: m }, Self { from: m, control: b, to: self.to })
    }
}

/// Interpolation that cannot leave the interval through rounding.
fn lerp(a: f64, b: f64, t: f64) -> f64 {
    (a + (b - a) * t).clamp(a.min(b), a.max(b))
}

/// Indices of the displays a point lies on; a point on a shared edge lies on both.
pub(super) fn containing(point: Point2D, displays: &[Rect2D]) -> Vec<usize> {
    displays.iter().enumerate().filter(|(_, d)| d.contains(point)).map(|(i, _)| i).collect()
}

pub(super) fn shares_index(a: &[usize], b: &[usize]) -> bool {
    a.iter().any(|i| b.contains(i))
}

pub(super) fn curve_inside(curve: &Curve, displays: &[Rect2D]) -> bool {
    fn inside(curve: &Curve, displays: &[Rect2D], depth: u32) -> bool {
        if rect_inside(&curve.bounds(), displays) {
            return true;
        }
        if depth >= 10 || !displays.iter().any(|d| d.contains(curve.at(0.5))) {
            return false;
        }
        let (a, b) = curve.halves();
        inside(&a, displays, depth + 1) && inside(&b, displays, depth + 1)
    }
    inside(curve, displays, 0)
}

/// Whether the displays together cover the whole rectangle.
fn rect_inside(query: &Rect2D, displays: &[Rect2D]) -> bool {
    let holds = |d: &Rect2D| {
        query.min_x() >= d.min_x() - EPS
            && query.max_x() <= d.max_x() + EPS
            && query.min_y() >= d.min_y() - EPS
            && query.max_y() <= d.max_y() + EPS
    };
    if displays.iter().any(holds) {
        return true;
    }
    if query.width <= EPS && query.height <= EPS {
        return false;
    }
    if query.width <= EPS {
        return column_covered(query.min_x(), query, displays);
    }
    // Between two neighbouring vertical display edges, coverage does not change, so checking one
    // column per slab is exact.
    let mut edges = vec![query.min_x(), query.max_x()];
    edges.extend(
        displays.iter().flat_map(|d| [d.min_x(), d.max_x()]).filter(|x| *x > query.min_x() + EPS && *x < query.max_x() - EPS),
    );
    edges.sort_by(f64::total_cmp);
    edges.windows(2).filter(|pair| pair[1] - pair[0] > EPS).all(|pair| column_covered(0.5 * (pair[0] + pair[1]), query, displays))
}

fn column_covered(x: f64, query: &Rect2D, displays: &[Rect2D]) -> bool {
    let mut spans: Vec<(f64, f64)> = displays
        .iter()
        .filter(|d| x >= d.min_x() - EPS && x <= d.max_x() + EPS)
        .map(|d| (query.min_y().max(d.min_y()), query.max_y().min(d.max_y())))
        .filter(|(low, high)| *high >= low - EPS)
        .collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut covered = query.min_y();
    let mut any = false;
    for (low, high) in spans {
        if low > covered + EPS {
            return false;
        }
        any = true;
        covered = covered.max(high);
    }
    any && covered >= query.max_y() - EPS
}

/// Half the side of the largest square around `point` that stays on the displays, up to
/// `max_probe`; -1 when the point is on none of them.
pub(super) fn clearance(point: Point2D, displays: &[Rect2D], max_probe: f64) -> f64 {
    if !displays.iter().any(|d| d.contains(point)) {
        return -1.0;
    }
    let fits = |r: f64| rect_inside(&Rect2D::new(point.x - r, point.y - r, 2.0 * r, 2.0 * r), displays);
    if fits(max_probe) {
        return max_probe;
    }
    let (mut low, mut high) = (0.0, max_probe);
    for _ in 0..10 {
        let middle = 0.5 * (low + high);
        if fits(middle) { low = middle } else { high = middle }
    }
    low
}

/// Smallest [`clearance`] at nine points along the curve, excluding its ends.
pub(super) fn interior_clearance(curve: &Curve, displays: &[Rect2D]) -> f64 {
    let mut smallest = EDGE_MARGIN;
    for step in 1..=9 {
        smallest = smallest.min(clearance(curve.at(f64::from(step) * 0.1), displays, smallest));
        if smallest <= 0.0 {
            break;
        }
    }
    smallest
}
