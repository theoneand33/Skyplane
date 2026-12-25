//! A deterministic, human-like pointer path between two screen points.
//!
//! The path follows a minimum-jerk profile along a restrained arc, or along a smooth route through
//! several displays. It stays on the displays, keeps away from their outer edges, never overshoots
//! and always fits the time budget between a click's preview and its revalidation.

mod geometry;
mod route;

use crate::models::{Point2D, Rect2D};
use geometry::{Curve, EDGE_MARGIN, clearance, containing, curve_inside, interior_clearance, shares_index};

/// Each action waits for its move, so moves are only as long as it takes to see where the pointer goes.
const MAX_DURATION: f64 = 0.090;
const MIN_MOVING_DURATION: f64 = 0.020;
const DURATION_LOG_SCALE: f64 = 0.0145;
const DURATION_REFERENCE: f64 = 18.0;

const ARC_MIN_DISTANCE: f64 = 12.0;
const ARC_MAX_DEFLECTION: f64 = 32.0;
const ARC_SLOPE: f64 = 0.045;
const ARC_SOFTENER: f64 = 60.0;

/// Clearance a path across displays keeps from the corner between them.
const CROSS_DISPLAY_CLEARANCE: f64 = 8.0;

#[derive(Debug, Clone)]
pub struct PointerTrajectory {
    start: Point2D,
    target: Point2D,
    duration: f64,
    /// Curves in travel order, with the distance at which each one starts.
    segments: Vec<(f64, Curve)>,
    length: f64,
}

impl PointerTrajectory {
    /// Returns `None` when a coordinate or display is not a finite, non-empty shape, when an end
    /// point is on no display, or when the displays offer no connected way between them.
    pub fn new(start: Point2D, target: Point2D, displays: &[Rect2D]) -> Option<Self> {
        if !start.is_finite() || !target.is_finite() || displays.is_empty() {
            return None;
        }
        let distance = start.distance(target);
        if !distance.is_finite() || !displays.iter().all(is_valid_display) {
            return None;
        }
        let from = containing(start, displays);
        let to = containing(target, displays);
        if from.is_empty() || to.is_empty() {
            return None;
        }
        if start == target {
            return Some(Self { start, target, duration: 0.0, segments: Vec::new(), length: 0.0 });
        }

        let same_display = shares_index(&from, &to);
        let portals = route::portals(displays);
        if !same_display && !route::connected(&from, &to, displays.len(), &portals) {
            return None;
        }
        let curves = match single_arc(start, target, distance, same_display, displays) {
            Some(arc) => vec![arc],
            None => route::build(start, target, (&from, &to), displays, &portals)?,
        };

        let mut length = 0.0;
        let mut segments = Vec::with_capacity(curves.len());
        for curve in curves {
            let own = curve.length();
            if own > 1e-9 {
                segments.push((length, curve));
                length += own;
            }
        }
        if !length.is_finite() || (segments.is_empty() && !same_display) {
            return None;
        }
        Some(Self { start, target, duration: duration_for(length), segments, length })
    }

    /// Travel time in seconds, at most 0.175.
    pub fn duration(&self) -> f64 {
        self.duration
    }

    /// The pointer position after `elapsed` seconds: exactly the start at or before zero, exactly
    /// the target once the duration has passed.
    pub fn position(&self, elapsed: f64) -> Point2D {
        if self.duration <= 0.0 {
            return self.target;
        }
        if elapsed.is_nan() || elapsed <= 0.0 {
            return self.start;
        }
        if elapsed >= self.duration {
            return self.target;
        }
        let t = elapsed / self.duration;
        // Flash-Hogan minimum-jerk polynomial.
        let progress = t * t * t * (10.0 + t * (-15.0 + 6.0 * t));
        // One curve is followed by its own parameter; a route is followed by distance, so its speed
        // does not change where two curves meet.
        if let [(_, curve)] = self.segments.as_slice() {
            return curve.at(progress);
        }
        let travelled = progress * self.length;
        let index = self.segments.partition_point(|(from, _)| *from < travelled).max(1) - 1;
        let Some((from, curve)) = self.segments.get(index) else { return self.target };
        let to = self.segments.get(index + 1).map_or(self.length, |next| next.0);
        curve.at(((travelled - from) / (to - from)).clamp(0.0, 1.0))
    }
}

fn is_valid_display(rect: &Rect2D) -> bool {
    [rect.x, rect.y, rect.width, rect.height, rect.max_x(), rect.max_y()].iter().all(|v| v.is_finite())
        && rect.width > 0.0
        && rect.height > 0.0
        && rect.max_x() > rect.x
        && rect.max_y() > rect.y
}

fn duration_for(distance: f64) -> f64 {
    if distance <= 0.0 {
        return 0.0;
    }
    (MIN_MOVING_DURATION + DURATION_LOG_SCALE * (1.0 + distance / DURATION_REFERENCE).ln()).min(MAX_DURATION)
}

fn wanted_deflection(distance: f64) -> f64 {
    if distance <= ARC_MIN_DISTANCE {
        return 0.0;
    }
    (ARC_SLOPE * (distance - ARC_MIN_DISTANCE) * (distance / (distance + ARC_SOFTENER))).min(ARC_MAX_DEFLECTION)
}

struct Arc {
    curve: Curve,
    deflection: f64,
    clearance: f64,
}

/// One gentle arc from start to target, or a straight line when no arc is safe. `None` when even
/// the straight line would leave the displays or touch the corner between them.
fn single_arc(start: Point2D, target: Point2D, distance: f64, same_display: bool, displays: &[Rect2D]) -> Option<Curve> {
    let ux = (target.x - start.x) / distance;
    let uy = (target.y - start.y) / distance;
    let line = Curve::line(start, target);
    let middle = line.control;

    // Prefer the side that bends upward, and to the right for vertical moves.
    let (a, b) = (Point2D::new(-uy, ux), Point2D::new(uy, -ux));
    let a_first = if (a.y - b.y).abs() > 1e-9 { a.y < b.y } else { a.x >= b.x };
    let (first, second) = if a_first { (a, b) } else { (b, a) };

    let line_inside = curve_inside(&line, displays);
    let line_clearance = if line_inside { interior_clearance(&line, displays) } else { -1.0 };
    let required = if same_display {
        line_clearance.clamp(0.0, EDGE_MARGIN)
    } else {
        clearance(start, displays, EDGE_MARGIN).min(clearance(target, displays, EDGE_MARGIN)).clamp(0.0, CROSS_DISPLAY_CLEARANCE)
    };

    let wanted = wanted_deflection(distance);
    let bend = |normal: Point2D, deflection: f64| -> Option<Arc> {
        let control = Point2D::new(middle.x + 2.0 * deflection * normal.x, middle.y + 2.0 * deflection * normal.y);
        let curve = Curve { from: start, control, to: target };
        if !control.is_finite() || !curve_inside(&curve, displays) {
            return None;
        }
        let clearance = interior_clearance(&curve, displays);
        (clearance + 1e-6 >= required).then_some(Arc { curve, deflection, clearance })
    };
    let best_on = |normal: Point2D| -> Option<Arc> {
        if wanted <= 0.0 {
            return None;
        }
        if let Some(full) = bend(normal, wanted) {
            return Some(full);
        }
        if !line_inside {
            // The straight line cuts a corner; a partial arc may still clear it.
            return (1..=8).rev().find_map(|step| bend(normal, wanted * f64::from(step) / 8.0));
        }
        let (mut low, mut high, mut best) = (0.0, wanted, None);
        for _ in 0..10 {
            let middle = 0.5 * (low + high);
            match bend(normal, middle) {
                Some(arc) => {
                    low = middle;
                    best = Some(arc);
                }
                None => high = middle,
            }
        }
        best.filter(|arc| arc.deflection > 1e-3)
    };

    match (best_on(first), best_on(second)) {
        (Some(p), Some(s)) => {
            let second_bends_more = p.deflection + 0.5 < s.deflection;
            let first_bends_more = s.deflection + 0.5 < p.deflection;
            let first_hugs_edge = p.clearance + 2.0 < s.clearance && p.clearance < EDGE_MARGIN - 0.5;
            Some(if second_bends_more || (!first_bends_more && first_hugs_edge) { s.curve } else { p.curve })
        }
        (Some(arc), None) | (None, Some(arc)) => Some(arc.curve),
        (None, None) => (line_inside && (same_display || line_clearance + 1e-6 >= required)).then_some(line),
    }
}
