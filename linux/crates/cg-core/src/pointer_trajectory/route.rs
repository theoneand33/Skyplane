//! Routes through several displays: the shortest way through the openings between them, with
//! rounded corners.

use super::CROSS_DISPLAY_CLEARANCE;
use super::geometry::{Curve, EDGE_MARGIN, clearance, curve_inside, shares_index};
use crate::models::{Point2D, Rect2D};

const SEAM_TOLERANCE: f64 = 1e-6;
const MIN_OPENING: f64 = 1e-3;
const OPENING_INSET_CAP: f64 = 16.0;
const OPENING_INSET_FRACTION: f64 = 0.25;
const MAX_FILLET_RADIUS: f64 = 72.0;

/// Where two displays touch or overlap, shrunk away from its corners. A shared edge is an area
/// without width or height.
pub(super) struct Portal {
    displays: [usize; 2],
    area: Rect2D,
}

impl Portal {
    /// Points on the opening used to search for the shortest route.
    fn anchors(&self) -> Vec<Point2D> {
        let a = &self.area;
        let middle = Point2D::new(a.x + 0.5 * a.width, a.y + 0.5 * a.height);
        let mut points = vec![middle];
        for corner in [
            Point2D::new(a.min_x(), a.min_y()),
            Point2D::new(a.max_x(), a.min_y()),
            Point2D::new(a.min_x(), a.max_y()),
            Point2D::new(a.max_x(), a.max_y()),
        ] {
            if points.iter().all(|p| p.distance(corner) > 1e-6) {
                points.push(corner);
            }
        }
        points
    }

    /// The point of the opening that makes the way from `a` over it to `b` shortest.
    fn best_point(&self, a: Point2D, b: Point2D) -> Point2D {
        let area = &self.area;
        if let Some((t0, t1)) = clip(a, b, area) {
            let t = 0.5 * (t0 + t1);
            return Point2D::new(
                (a.x + (b.x - a.x) * t).clamp(area.min_x(), area.max_x()),
                (a.y + (b.y - a.y) * t).clamp(area.min_y(), area.max_y()),
            );
        }
        // The straight way misses the opening; the best point is on one of its edges.
        let vertical = |x: f64| {
            let (da, db) = ((a.x - x).abs(), (b.x - x).abs());
            Point2D::new(x, reflect(a.y, b.y, da, db).clamp(area.min_y(), area.max_y()))
        };
        let horizontal = |y: f64| {
            let (da, db) = ((a.y - y).abs(), (b.y - y).abs());
            Point2D::new(reflect(a.x, b.x, da, db).clamp(area.min_x(), area.max_x()), y)
        };
        [vertical(area.min_x()), vertical(area.max_x()), horizontal(area.min_y()), horizontal(area.max_y())]
            .into_iter()
            .min_by(|p, q| {
                let cost = |point: Point2D| a.distance(point) + point.distance(b);
                cost(*p).total_cmp(&cost(*q))
            })
            .expect("four candidates")
    }
}

/// Crossing position on a line at distance `da` from `a` and `db` from `b`.
fn reflect(a: f64, b: f64, da: f64, db: f64) -> f64 {
    if da + db > 1e-12 { (db * a + da * b) / (da + db) } else { 0.5 * (a + b) }
}

/// Liang-Barsky clipping: the part of the segment inside the rectangle, as two parameters.
fn clip(a: Point2D, b: Point2D, rect: &Rect2D) -> Option<(f64, f64)> {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let (mut t0, mut t1) = (0.0_f64, 1.0_f64);
    for (p, q) in [(-dx, a.x - rect.min_x()), (dx, rect.max_x() - a.x), (-dy, a.y - rect.min_y()), (dy, rect.max_y() - a.y)] {
        if p.abs() <= 1e-12 {
            if q < -1e-12 {
                return None;
            }
        } else if p < 0.0 {
            t0 = t0.max(q / p);
        } else {
            t1 = t1.min(q / p);
        }
    }
    (t0 <= t1).then_some((t0, t1))
}

pub(super) fn portals(displays: &[Rect2D]) -> Vec<Portal> {
    let mut portals = Vec::new();
    for (i, a) in displays.iter().enumerate() {
        for (j, b) in displays.iter().enumerate().skip(i + 1) {
            let (x0, x1) = (a.min_x().max(b.min_x()), a.max_x().min(b.max_x()));
            let (y0, y1) = (a.min_y().max(b.min_y()), a.max_y().min(b.max_y()));
            let (dx, dy) = (x1 - x0, y1 - y0);
            let inset = |length: f64| (length * OPENING_INSET_FRACTION).min(OPENING_INSET_CAP);
            let wide = dx >= MIN_OPENING;
            let tall = dy >= MIN_OPENING;
            let area = if wide && tall {
                Rect2D::new(x0 + inset(dx), y0 + inset(dy), dx - 2.0 * inset(dx), dy - 2.0 * inset(dy))
            } else if tall && dx.abs() <= SEAM_TOLERANCE {
                Rect2D::new(0.5 * (x0 + x1), y0 + inset(dy), 0.0, dy - 2.0 * inset(dy))
            } else if wide && dy.abs() <= SEAM_TOLERANCE {
                Rect2D::new(x0 + inset(dx), 0.5 * (y0 + y1), dx - 2.0 * inset(dx), 0.0)
            } else {
                continue;
            };
            portals.push(Portal { displays: [i, j], area });
        }
    }
    portals
}

pub(super) fn connected(from: &[usize], to: &[usize], count: usize, portals: &[Portal]) -> bool {
    let mut seen = vec![false; count];
    let mut queue = from.to_vec();
    while let Some(current) = queue.pop() {
        if to.contains(&current) {
            return true;
        }
        if std::mem::replace(&mut seen[current], true) {
            continue;
        }
        for portal in portals {
            let [a, b] = portal.displays;
            if a == current {
                queue.push(b);
            } else if b == current {
                queue.push(a);
            }
        }
    }
    false
}

pub(super) fn build(
    start: Point2D,
    target: Point2D,
    (from, to): (&[usize], &[usize]),
    displays: &[Rect2D],
    portals: &[Portal],
) -> Option<Vec<Curve>> {
    let mut waypoints = shortest_way(start, target, from, to, portals)?;
    // Pull the route tight: move each crossing to the best point of its opening.
    for _ in 0..8 {
        for i in 1..waypoints.len() - 1 {
            if let Some(portal) = waypoints[i].1 {
                waypoints[i].0 = portals[portal].best_point(waypoints[i - 1].0, waypoints[i + 1].0);
            }
        }
    }
    let mut corners = vec![start];
    for (point, _) in &waypoints[1..waypoints.len() - 1] {
        if corners[corners.len() - 1].distance(*point) > 1e-9 && point.distance(target) > 1e-9 {
            corners.push(*point);
        }
    }
    corners.push(target);

    let curves = round_corners(&corners, displays);
    curves.iter().all(|c| curve_inside(c, displays)).then_some(curves)
}

/// Dijkstra over the start, the target and the anchors of every opening.
fn shortest_way(
    start: Point2D,
    target: Point2D,
    from: &[usize],
    to: &[usize],
    portals: &[Portal],
) -> Option<Vec<(Point2D, Option<usize>)>> {
    struct Node<'a> {
        point: Point2D,
        displays: &'a [usize],
        portal: Option<usize>,
    }
    let mut nodes = vec![Node { point: start, displays: from, portal: None }, Node { point: target, displays: to, portal: None }];
    for (index, portal) in portals.iter().enumerate() {
        nodes.extend(portal.anchors().into_iter().map(|point| Node { point, displays: &portal.displays, portal: Some(index) }));
    }

    let mut distance = vec![f64::INFINITY; nodes.len()];
    let mut previous = vec![None; nodes.len()];
    let mut settled = vec![false; nodes.len()];
    distance[0] = 0.0;
    loop {
        let current = (0..nodes.len())
            .filter(|i| !settled[*i] && distance[*i].is_finite())
            .min_by(|a, b| distance[*a].total_cmp(&distance[*b]))?;
        if current == 1 {
            break;
        }
        settled[current] = true;
        for next in 0..nodes.len() {
            let same_opening = nodes[current].portal.is_some() && nodes[current].portal == nodes[next].portal;
            if settled[next] || same_opening || !shares_index(nodes[current].displays, nodes[next].displays) {
                continue;
            }
            let candidate = distance[current] + nodes[current].point.distance(nodes[next].point);
            if candidate < distance[next] {
                distance[next] = candidate;
                previous[next] = Some(current);
            }
        }
    }
    let mut way = Vec::new();
    let mut cursor = Some(1);
    while let Some(index) = cursor {
        way.push((nodes[index].point, nodes[index].portal));
        cursor = previous[index];
    }
    way.reverse();
    Some(way)
}

/// Joins the corners with lines whose meeting points are replaced by curves, so the direction of
/// travel never jumps.
fn round_corners(corners: &[Point2D], displays: &[Rect2D]) -> Vec<Curve> {
    let mut curves = Vec::new();
    let mut at = corners[0];
    let line_to = |curves: &mut Vec<Curve>, at: &mut Point2D, to: Point2D| {
        if at.distance(to) > 1e-7 {
            curves.push(Curve::line(*at, to));
        }
        *at = to;
    };
    for window in corners.windows(3) {
        let [before, corner, after] = [window[0], window[1], window[2]];
        match fillet(before, corner, after, displays) {
            Some(curve) => {
                line_to(&mut curves, &mut at, curve.from);
                at = curve.to;
                curves.push(curve);
            }
            None => line_to(&mut curves, &mut at, corner),
        }
    }
    line_to(&mut curves, &mut at, corners[corners.len() - 1]);
    curves
}

/// The widest curve around a corner that stays on the displays, or `None` when the corner is
/// straight or has no room.
fn fillet(before: Point2D, corner: Point2D, after: Point2D, displays: &[Rect2D]) -> Option<Curve> {
    let (in_length, out_length) = (before.distance(corner), corner.distance(after));
    let widest = MAX_FILLET_RADIUS.min(0.45 * in_length.min(out_length));
    if widest <= 1e-3 {
        return None;
    }
    let incoming = Point2D::new((corner.x - before.x) / in_length, (corner.y - before.y) / in_length);
    let outgoing = Point2D::new((after.x - corner.x) / out_length, (after.y - corner.y) / out_length);
    if incoming.x * outgoing.x + incoming.y * outgoing.y > 0.9999 {
        return None;
    }
    let required = (clearance(corner, displays, EDGE_MARGIN) * 0.5).clamp(0.0, CROSS_DISPLAY_CLEARANCE);
    let around = |radius: f64| {
        let curve = Curve {
            from: Point2D::new(corner.x - incoming.x * radius, corner.y - incoming.y * radius),
            control: corner,
            to: Point2D::new(corner.x + outgoing.x * radius, corner.y + outgoing.y * radius),
        };
        let fits = curve_inside(&curve, displays) && clearance(curve.at(0.5), displays, EDGE_MARGIN) + 1e-6 >= required;
        fits.then_some(curve)
    };
    if let Some(curve) = around(widest) {
        return Some(curve);
    }
    let (mut low, mut high, mut best) = (0.0, widest, None);
    for _ in 0..10 {
        let middle = 0.5 * (low + high);
        match around(middle) {
            Some(curve) => {
                low = middle;
                best = Some(curve);
            }
            None => high = middle,
        }
    }
    best
}
