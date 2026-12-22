//! Finds a free place for a card near what it is about.

use crate::placement::Rect;

/// The gap to the other boxes, and to the bar, that a card tries to keep.
const APART: f32 = 9.0;
const FROM_BAR: f32 = 8.0;
/// Where a card is tried around the bar and the other boxes.
const BESIDE: f32 = 12.0;
const MOST_AXES: usize = 12;

pub struct Around<'a> {
    /// Cards stay inside this.
    pub area: Rect,
    pub bar: Option<Rect>,
    pub others: &'a [Rect],
}

/// The place for a card of `size` that keeps `gap` to its `target`. If nothing is free, the place that
/// covers the least.
pub fn place(size: (f32, f32), target: Rect, gap: f32, around: &Around) -> Rect {
    let Around { area, bar, others } = around;
    let mut best = (f32::INFINITY, Rect { x: area.x, y: area.y, w: size.0, h: size.1 });
    let mut is_free = |[x, y]: [f32; 2]| {
        let candidate = Rect {
            x: x.min(area.right() - size.0).max(area.x),
            y: y.min(area.bottom() - size.1).max(area.y),
            w: size.0,
            h: size.1,
        };
        let covers = |other: &Rect, grown: f32, base: f32| match candidate.overlap(&other.grown(grown)) {
            0.0 => 0.0,
            overlap => base + overlap,
        };
        let penalty = bar.map_or(0.0, |bar| covers(&bar, FROM_BAR, 1e9))
            + others.iter().map(|other| covers(other, APART, 1000.0)).sum::<f32>()
            + covers(&target, gap - 1.0, 1000.0);
        if penalty < best.0 {
            best = (penalty, candidate);
        }
        penalty == 0.0
    };
    let beside = |of: &Rect, margin: f32| {
        let [x, y] = target.middle();
        [
            [of.right() + margin, y - size.1 / 2.0],
            [of.x - size.0 - margin, y - size.1 / 2.0],
            [x - size.0 / 2.0, of.y - size.1 - margin],
            [x - size.0 / 2.0, of.bottom() + margin],
        ]
    };
    let mut candidates = beside(&target, gap).to_vec();
    candidates.extend(bar.iter().chain(others.iter()).flat_map(|other| beside(other, BESIDE)));
    if !candidates.iter().any(|&corner| is_free(corner)) {
        let axis = |of: usize, edges: [f32; 2]| {
            let mut values: Vec<f32> = candidates.iter().map(|corner| corner[of]).chain(edges).collect();
            values.sort_by(f32::total_cmp);
            values.dedup();
            // The edges and an even choice of what lies between them.
            let step = values.len().div_ceil(MOST_AXES);
            values.into_iter().step_by(step).chain(edges).collect::<Vec<_>>()
        };
        let xs = axis(0, [area.x, area.right() - size.0]);
        let ys = axis(1, [area.y, area.bottom() - size.1]);
        let _ = xs.iter().any(|&x| ys.iter().any(|&y| is_free([x, y])));
    }
    best.1
}
