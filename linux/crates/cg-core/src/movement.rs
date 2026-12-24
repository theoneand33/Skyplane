//! Tells from two pictures how far what they show was scrolled.
//!
//! Each picture is kept as the brightness of narrow strips: one pixel long in the direction of the scroll, and
//! as wide as a few letters across it. A lane of strips in which little changed is left out, so a sidebar that
//! stays where it is does not count against a page that moves beside it.

use crate::models::Rect2D;
use std::ops::Range;

/// How wide a strip is, in pixels of the picture.
const STRIP: usize = 32;
/// How much the brightness of a strip may differ and still be the same: pictures are made smaller, and that
/// falls on other pixels once the content has moved.
const TOLERANCE: i32 = 7;
/// Fewer changed strips than one in this many are a cursor or a clock.
const FEW: usize = 200;
/// How much of what changed has to be found again elsewhere: this much if only a sliver of it can be in both
/// pictures, since any two texts have slivers that look alike, and less by `EASE` the more that is.
const FOUND: f64 = 0.92;
const EASE: f64 = 0.3;
/// How many of the edges in a lane have to have changed for it to be a part of what moved.
const ACTIVE: f64 = 0.4;
/// Fewer strips than this prove nothing.
const PROOF: usize = 24;
/// Comparing more strips than this makes the answer slower and not better.
const ENOUGH: usize = 2_000;

/// What a scroll did.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Movement {
    Still,
    /// By this many pixels of the picture, in the direction of the scroll.
    Moved(f64),
    /// Something changed, but it cannot be told whether that was the scroll.
    Unsure,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    Vertical,
    Horizontal,
}

/// The brightness of a picture, strip by strip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shades {
    vertical: Strips,
    horizontal: Strips,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Strips {
    lanes: usize,
    /// Lane by lane within each pixel row, or column.
    cells: Vec<u8>,
}

impl Shades {
    /// `luma` gives the brightness at a pixel, from 0 to 255.
    pub fn new(width: usize, height: usize, luma: impl Fn(usize, usize) -> u8) -> Self {
        let lanes = |across: usize| across.div_ceil(STRIP).max(1);
        let (columns, rows) = (lanes(width), lanes(height));
        let (mut down, mut along) = (vec![0_u32; height * columns], vec![0_u32; width * rows]);
        for y in 0..height {
            for x in 0..width {
                let value = u32::from(luma(x, y));
                down[y * columns + x / STRIP] += value;
                along[x * rows + y / STRIP] += value;
            }
        }
        let strips = |sums: Vec<u32>, lanes: usize, across: usize| {
            let size = |lane: usize| (across - lane * STRIP).min(STRIP) as u32;
            Strips {
                lanes,
                cells: sums.iter().enumerate().map(|(index, sum)| (sum / size(index % lanes).max(1)) as u8).collect(),
            }
        };
        Self { vertical: strips(down, columns, width), horizontal: strips(along, rows, height) }
    }

    /// How far the view of `area`, in pixels of the picture, moved from this picture to `now`, if it was
    /// scrolled along `axis`: down or right, or `is_back`.
    pub fn movement(&self, now: &Self, area: Rect2D, axis: Axis, is_back: bool) -> Movement {
        let (before, after) = match axis {
            Axis::Vertical => (&self.vertical, &now.vertical),
            Axis::Horizontal => (&self.horizontal, &now.horizontal),
        };
        let (from, to, left, right) = match axis {
            Axis::Vertical => (area.min_y(), area.max_y(), area.min_x(), area.max_x()),
            Axis::Horizontal => (area.min_x(), area.max_x(), area.min_y(), area.max_y()),
        };
        if before.lanes != after.lanes || before.cells.len() != after.cells.len() {
            return Movement::Unsure;
        }
        let length = before.cells.len() / before.lanes;
        let (from, to) = (from.max(0.0).ceil() as usize, (to.max(0.0) as usize).min(length));
        let (first, last) = ((left.max(0.0) as usize).div_ceil(STRIP), (right.max(0.0) as usize / STRIP).min(before.lanes));
        if from + 2 >= to || first >= last {
            return Movement::Unsure;
        }
        moved(before, after, from..to, first..last, is_back)
    }
}

impl Strips {
    fn at(&self, place: usize, lane: usize) -> i32 {
        i32::from(self.cells[place * self.lanes + lane])
    }

    /// Whether there is an edge, such as that of a line of text. Empty space looks the same everywhere.
    fn is_edge(&self, place: usize, lane: usize) -> bool {
        (self.at(place, lane) - self.at(place - 1, lane)).abs() > TOLERANCE
    }
}

fn moved(before: &Strips, after: &Strips, places: Range<usize>, lanes: Range<usize>, is_back: bool) -> Movement {
    let is_same = |was: i32, is: i32| (was - is).abs() <= TOLERANCE;
    let (mut changed, mut edges) = (0, Vec::new());
    for lane in lanes.clone() {
        let has_changed = |place: &usize| !is_same(before.at(*place, lane), after.at(*place, lane));
        changed += places.clone().filter(has_changed).count();
        let own: Vec<_> = (places.start + 1..places.end).filter(|place| after.is_edge(*place, lane)).collect();
        // What contradicts a shift counts too, so all of a lane that moved is compared.
        if own.iter().filter(|place| has_changed(place)).count() as f64 >= own.len() as f64 * ACTIVE {
            edges.extend(own.into_iter().map(|place| (place, lane)));
        }
    }
    if changed * FEW < places.len() * lanes.len() {
        return Movement::Still;
    }
    let stride = edges.len().div_ceil(ENOUGH).max(1);
    let edges: Vec<_> = edges.into_iter().step_by(stride).collect();
    // Between two pixels the brightness lies between theirs.
    let is_there = |place: usize, lane: usize, value: i32| {
        let near = [place.max(places.start + 1) - 1, (place + 1).min(places.end - 1)].map(|near| before.at(near, lane));
        let was = before.at(place, lane);
        let (low, high) = ((was + near[0].min(near[1]).min(was)) / 2, (was + near[0].max(near[1]).max(was)) / 2);
        (low - TOLERANCE..=high + TOLERANCE).contains(&value) && has_edge(before, place, lane, &places)
    };
    // How much better than needed a shift explains the picture.
    let merit = |by: usize| {
        let (mut seen, mut found) = (0, 0);
        for &(place, lane) in &edges {
            let was = if is_back { place.checked_sub(by) } else { place.checked_add(by) };
            let Some(was) = was.filter(|was| places.contains(was)) else { continue };
            seen += 1;
            found += usize::from(is_there(was, lane, after.at(place, lane)));
        }
        let in_both = 1.0 - by as f64 / places.len() as f64;
        if seen < PROOF { f64::NEG_INFINITY } else { found as f64 / seen as f64 - (FOUND - EASE * in_both) }
    };
    match (1..places.len()).map(|by| (by, merit(by))).max_by(|(_, a), (_, b)| a.total_cmp(b)) {
        Some((by, merit)) if merit >= 0.0 => Movement::Moved(by as f64),
        _ => Movement::Unsure,
    }
}

fn has_edge(strips: &Strips, place: usize, lane: usize, places: &Range<usize>) -> bool {
    let near = place.max(places.start + 1)..(place + 2).min(places.end);
    near.into_iter().any(|near| (strips.at(near, lane) - strips.at(near - 1, lane)).abs() > TOLERANCE / 2)
}
