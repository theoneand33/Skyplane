//! Where the bar sits. All sizes are points; `area` is the part of the screen that panels leave
//! free, with its origin at the top left.

use cg_core::models::{Point2D, Rect2D};
use serde::{Deserialize, Serialize};

/// The space between the bar and the edges of the area.
pub const EDGE: f32 = 10.0;
const BOTTOM: f32 = 22.0;
/// How near the bar must come to the middle or to an edge to snap to it.
const SNAP_TO_MIDDLE: f32 = 18.0;
const SNAP_TO_EDGE: f32 = 14.0;
/// What a drag can miss a preset by and still mean it.
const SLACK: f32 = 4.0;

/// The bar at rest. Its middle stays where it is while the bar changes its size.
pub const RESTING: (f32, f32) = (240.0, 40.0);
/// The bar at rest in minimal mode, which shows only its mark.
pub const MINIMAL: (f32, f32) = (40.0, 40.0);

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub enum Position {
    BottomLeft,
    #[default]
    BottomCenter,
    BottomRight,
    TopCenter,
    /// How far along the free space the bar is, from 0 to 1, so it fits any screen.
    Custom {
        x: f32,
        y: f32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn contains(&self, [x, y]: [f32; 2]) -> bool {
        (self.x..self.right()).contains(&x) && (self.y..self.bottom()).contains(&y)
    }

    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    pub fn middle(&self) -> [f32; 2] {
        [self.x + self.w / 2.0, self.y + self.h / 2.0]
    }

    /// The same place in points of which there are `by` times as many.
    pub fn scaled(&self, by: f32) -> Self {
        Self { x: self.x * by, y: self.y * by, w: self.w * by, h: self.h * by }
    }

    /// Larger by `by` on every side.
    pub fn grown(&self, by: f32) -> Self {
        Self { x: self.x - by, y: self.y - by, w: self.w + 2.0 * by, h: self.h + 2.0 * by }
    }

    /// The area both share, or 0.
    pub fn overlap(&self, other: &Self) -> f32 {
        let w = self.right().min(other.right()) - self.x.max(other.x);
        let h = self.bottom().min(other.bottom()) - self.y.max(other.y);
        w.max(0.0) * h.max(0.0)
    }
}

impl Position {
    /// The top left corner of the resting bar.
    pub fn corner(self, area: (f32, f32)) -> [f32; 2] {
        let [left, top, right, bottom] = limits(area);
        let middle = (area.0 - RESTING.0) / 2.0;
        let rail = area.1 - BOTTOM - RESTING.1;
        let corner = match self {
            Self::BottomLeft => [left, rail],
            Self::BottomCenter => [middle, rail],
            Self::BottomRight => [right, rail],
            Self::TopCenter => [middle, top],
            Self::Custom { x, y } => [left + (right - left) * x.clamp(0.0, 1.0), top + (bottom - top) * y.clamp(0.0, 1.0)],
        };
        clamp(corner, area)
    }

    /// The position to remember for a bar left at `corner`.
    pub fn at(corner: [f32; 2], area: (f32, f32)) -> Self {
        let is_near = |preset: &Self| {
            let [x, y] = preset.corner(area);
            (x - corner[0]).abs() <= SLACK && (y - corner[1]).abs() <= SLACK
        };
        let share = |value: f32, from: f32, to: f32| ((value - from) / (to - from).max(1.0)).clamp(0.0, 1.0);
        let [left, top, right, bottom] = limits(area);
        [Self::BottomCenter, Self::TopCenter, Self::BottomLeft, Self::BottomRight]
            .into_iter()
            .find(is_near)
            .unwrap_or(Self::Custom { x: share(corner[0], left, right), y: share(corner[1], top, bottom) })
    }
}

/// The screen for the bar: the one with the `wanted` name while it is connected, or else the primary one.
/// `screens` are names, and whether each is the primary one.
pub fn bar_screen(screens: &[(Option<&str>, bool)], wanted: Option<&str>) -> usize {
    let named = wanted.and_then(|wanted| screens.iter().position(|(name, _)| *name == Some(wanted)));
    named.or_else(|| screens.iter().position(|(_, primary)| *primary)).unwrap_or(0)
}

/// The one of the `screens` that shows `point`, or else the one closest to it.
pub fn nearest_screen(screens: &[Rect2D], point: Point2D) -> usize {
    let outside = |value: f64, from: f64, length: f64| (from - value).max(value - (from + length)).max(0.0);
    let distance = |screen: &Rect2D| outside(point.x, screen.x, screen.width).hypot(outside(point.y, screen.y, screen.height));
    let nearest = screens.iter().enumerate().min_by(|(_, a), (_, b)| distance(a).total_cmp(&distance(b)));
    nearest.map_or(0, |(index, _)| index)
}

/// Where a bar dragged to `corner` goes, and whether it snapped to the middle.
pub fn drag(corner: [f32; 2], area: (f32, f32)) -> ([f32; 2], bool) {
    let [mut x, mut y] = corner;
    let [middle, bottom] = Position::BottomCenter.corner(area);
    let [_, top] = Position::TopCenter.corner(area);
    let snaps = (x - middle).abs() <= SNAP_TO_MIDDLE;
    if snaps {
        x = middle;
    }
    if let Some(rail) = [bottom, top].into_iter().find(|rail| (y - rail).abs() <= SNAP_TO_EDGE) {
        y = rail;
    }
    (clamp([x, y], area), snaps)
}

/// Whether the bar grows down, away from the upper half it is in.
pub fn opens_down(corner: [f32; 2], area: (f32, f32)) -> bool {
    corner[1] + RESTING.1 / 2.0 < area.1 / 2.0
}

/// The place of a bar of this size that rests at `corner`: the same middle, and the same edge on the
/// side from which it opens. A small bar stays centred on the resting one, and one that is larger than
/// the area gets what there is.
pub fn frame(corner: [f32; 2], size: (f32, f32), area: (f32, f32)) -> Rect {
    let (w, h) = (size.0.min(area.0 - 2.0 * EDGE).max(0.0), size.1.min(area.1 - 2.0 * EDGE).max(0.0));
    let growth = h - RESTING.1;
    let small = growth <= 8.0;
    let y = match (small, opens_down(corner, area)) {
        (true, _) => corner[1] - growth / 2.0,
        (false, true) => corner[1],
        (false, false) => corner[1] - growth,
    };
    let x = corner[0] + (RESTING.0 - w) / 2.0;
    let within = |value: f32, size: f32, area: f32| value.min(area - size - EDGE).max(EDGE);
    Rect { x: within(x, w, area.0), y: within(y, h, area.1), w, h }
}

/// The place of the minimal bar that rests at `corner`. It lies within the resting one, which it
/// becomes under the pointer: in the middle of the screen in its middle, and at a side at that side.
pub fn minimal_frame(corner: [f32; 2], area: (f32, f32)) -> Rect {
    let [left, _, right, _] = limits(area);
    let share = ((corner[0] - left) / (right - left).max(1.0)).clamp(0.0, 1.0);
    let (w, h) = MINIMAL;
    Rect { x: corner[0] + (RESTING.0 - w) * share, y: corner[1] + (RESTING.1 - h) / 2.0, w, h }
}

fn clamp([x, y]: [f32; 2], area: (f32, f32)) -> [f32; 2] {
    let [left, top, right, bottom] = limits(area);
    [x.min(right).max(left), y.min(bottom).max(top)]
}

/// The smallest and largest corner of the resting bar: left, top, right, bottom.
fn limits(area: (f32, f32)) -> [f32; 4] {
    [EDGE, EDGE, (area.0 - RESTING.0 - EDGE).max(EDGE), (area.1 - RESTING.1 - EDGE).max(EDGE)]
}
