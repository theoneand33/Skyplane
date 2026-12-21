//! Turns the model's coarse waypoints into a smooth, hand-drawn pointer path.
//!
//! The path is a centripetal Catmull-Rom spline (alpha 0.5), which never forms cusps or loops.

use crate::models::{Point2D, Rect2D};

const SPACING: f64 = 5.5;
const MAX_SAMPLES: usize = 240;
/// Ends closer than this close the shape into a loop.
const LOOP_GAP: f64 = 10.0;

/// Samples a stroke at even distances, inside `bounds`. A single point becomes a tiny drag, because
/// drawing apps ignore a stroke without length.
pub fn resample(waypoints: &[Point2D], bounds: Option<Rect2D>) -> Vec<Point2D> {
    let Some(first) = waypoints.first() else { return Vec::new() };
    let mut points = vec![*first];
    for (index, point) in waypoints.iter().enumerate().skip(1) {
        let gap = points[points.len() - 1].distance(*point);
        let is_last = index == waypoints.len() - 1;
        if gap >= 1.2 || (is_last && gap >= 0.25) {
            points.push(*point);
        }
    }
    match points.as_slice() {
        [only] => return dot(*only, bounds),
        [from, to] => return line(*from, *to, bounds),
        _ => {}
    }

    let last = points.len() - 1;
    let gap = points[last].distance(points[0]);
    let closed = points.len() >= 4 && gap <= LOOP_GAP;
    if closed {
        points[last] = points[0];
    }
    let length: f64 = points.windows(2).map(|w| w[0].distance(w[1])).sum();
    let spacing = SPACING.max(length / (MAX_SAMPLES - 1) as f64);

    let mut out = vec![clamp(points[0], bounds)];
    for i in 0..last {
        let (p1, p2) = (points[i], points[i + 1]);
        // A loop continues around the ring; an open stroke continues straight past its ends.
        let before = match (i, closed) {
            (0, true) => points[last - 1],
            (0, false) => Point2D::new(2.0 * p1.x - p2.x, 2.0 * p1.y - p2.y),
            _ => points[i - 1],
        };
        let after = match (i + 1 == last, closed) {
            (true, true) => points[1],
            (true, false) => Point2D::new(2.0 * p2.x - p1.x, 2.0 * p2.y - p1.y),
            _ => points[i + 2],
        };
        let steps = ((p1.distance(p2) / spacing).ceil() as usize).max(1);
        for step in 1..=steps {
            let sample = clamp(catmull_rom([before, p1, p2, after], step as f64 / steps as f64), bounds);
            let is_end = i + 1 == last && step == steps;
            if is_end || out[out.len() - 1].distance(sample) >= 0.35 {
                out.push(sample);
            }
        }
    }
    let end = clamp(points[last], bounds);
    if out[out.len() - 1].distance(end) > 0.25 {
        out.push(end);
    }
    out
}

fn dot(at: Point2D, bounds: Option<Rect2D>) -> Vec<Point2D> {
    let at = clamp(at, bounds);
    vec![at, clamp(Point2D::new(at.x + 1.8, at.y + 0.8), bounds)]
}

fn line(from: Point2D, to: Point2D, bounds: Option<Rect2D>) -> Vec<Point2D> {
    let length = from.distance(to);
    if length < 1.5 {
        return dot(from, bounds);
    }
    let steps = ((length / SPACING).ceil() as usize).clamp(2, MAX_SAMPLES - 1);
    (0..=steps)
        .map(|i| {
            let t = i as f64 / steps as f64;
            clamp(Point2D::new(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t), bounds)
        })
        .collect()
}

/// The spline between the two middle points, for `u` from 0 to 1.
fn catmull_rom(p: [Point2D; 4], u: f64) -> Point2D {
    let mut knots = [0.0; 4];
    for i in 1..4 {
        knots[i] = knots[i - 1] + p[i - 1].distance(p[i]).sqrt().max(1e-4);
    }
    let t = knots[1] + (knots[2] - knots[1]) * u;
    let mix = |a: Point2D, b: Point2D, ta: f64, tb: f64| {
        let w = (t - ta) / (tb - ta);
        Point2D::new(a.x * (1.0 - w) + b.x * w, a.y * (1.0 - w) + b.y * w)
    };
    let a = [mix(p[0], p[1], knots[0], knots[1]), mix(p[1], p[2], knots[1], knots[2]), mix(p[2], p[3], knots[2], knots[3])];
    let b = [mix(a[0], a[1], knots[0], knots[2]), mix(a[1], a[2], knots[1], knots[3])];
    mix(b[0], b[1], knots[1], knots[2])
}

fn clamp(p: Point2D, bounds: Option<Rect2D>) -> Point2D {
    let Some(b) = bounds else { return p };
    let axis = |v: f64, from: f64, length: f64| v.max(from + 1.0).min((from + length - 1.0).max(from + 1.0));
    Point2D::new(axis(p.x, b.x, b.width), axis(p.y, b.y, b.height))
}
