//! Finds colours in a picture.

use crate::capture::Picture;
use cg_core::models::{Point2D, Rect2D};

/// The model reads colours off a compressed picture, so it is never quite right.
const TOLERANCE: u8 = 40;
/// Fewer pixels in one piece are the edge of something else.
const MIN_PIXELS: usize = 9;

/// A colour to look for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Color {
    Exact {
        rgb: [u8; 3],
        tolerance: u8,
    },
    /// Every strong shade that people call by one name: from this angle of the colour wheel up to that one.
    Hue(u16, u16),
    White,
    Black,
}

impl Color {
    /// Reads `#RRGGBB` or a name. Only the first takes a tolerance.
    pub(super) fn parse(text: &str, tolerance: Option<u8>) -> Option<Self> {
        let text = text.trim().to_lowercase();
        if let Some(digits) = text.strip_prefix('#') {
            let number = u32::from_str_radix(digits, 16).ok().filter(|_| digits.len() == 6)?;
            let [_, rgb @ ..] = number.to_be_bytes();
            return Some(Self::Exact { rgb, tolerance: tolerance.unwrap_or(TOLERANCE) });
        }
        Some(match text.as_str() {
            "red" => Self::Hue(345, 15),
            "orange" => Self::Hue(15, 43),
            "yellow" => Self::Hue(43, 70),
            "green" => Self::Hue(70, 165),
            "cyan" => Self::Hue(165, 200),
            "blue" => Self::Hue(200, 260),
            "purple" => Self::Hue(260, 295),
            "pink" => Self::Hue(295, 345),
            "white" => Self::White,
            "black" => Self::Black,
            _ => return None,
        })
    }

    pub(super) fn matches(self, seen: [u8; 3]) -> bool {
        let [red, green, blue] = seen.map(i32::from);
        let (most, least) = (red.max(green).max(blue), red.min(green).min(blue));
        match self {
            Self::Exact { rgb, tolerance } => is_like(rgb, seen, tolerance),
            Self::White => least >= 225,
            Self::Black => most <= 40,
            Self::Hue(from, to) => {
                let spread = most - least;
                // Greys, and what is so pale or dark that it has no name of its own.
                if most < 90 || spread * 100 < most * 40 {
                    return false;
                }
                let angle = if most == red {
                    60 * (green - blue) / spread
                } else if most == green {
                    120 + 60 * (blue - red) / spread
                } else {
                    240 + 60 * (red - green) / spread
                };
                let (angle, from, to) = (angle.rem_euclid(360), i32::from(from), i32::from(to));
                if from < to { (from..to).contains(&angle) } else { angle >= from || angle < to }
            }
        }
    }
}

fn is_like(a: [u8; 3], b: [u8; 3], tolerance: u8) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= tolerance)
}

/// Whole pixels, the last ones not included.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Area {
    left: u32,
    top: u32,
    right: u32,
    bottom: u32,
}

impl Area {
    pub(super) fn new(rect: Rect2D) -> Self {
        let whole = |value: f64| value.clamp(0.0, f64::from(u32::MAX)) as u32;
        Self {
            left: whole(rect.x.floor()),
            top: whole(rect.y.floor()),
            right: whole(rect.max_x().ceil()),
            bottom: whole(rect.max_y().ceil()),
        }
    }

    pub(super) fn of(picture: &Picture) -> Self {
        Self { left: 0, top: 0, right: picture.width, bottom: picture.height }
    }

    pub(super) fn within(self, other: Self) -> Self {
        Self {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        }
    }

    fn width(self) -> usize {
        self.right.saturating_sub(self.left) as usize
    }

    fn height(self) -> usize {
        self.bottom.saturating_sub(self.top) as usize
    }

    pub(super) fn is_empty(self) -> bool {
        self.width() == 0 || self.height() == 0
    }

    fn pixels(self) -> impl Iterator<Item = (u32, u32)> {
        (self.top..self.bottom).flat_map(move |y| (self.left..self.right).map(move |x| (x, y)))
    }
}

/// Something of one colour.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Target {
    /// Its middle, or where it has no colour there, the nearest place that has. A click there hits it.
    pub at: Point2D,
    pub place: Rect2D,
}

/// The largest thing of that colour in the area, leaving out whatever touches `ignored`.
pub(super) fn find(picture: &Picture, area: Area, wanted: Color, ignored: Option<Rect2D>) -> Option<Target> {
    let area = area.within(Area::of(picture));
    let (width, height) = (area.width(), area.height());
    let mut is_open: Vec<bool> = area.pixels().map(|(x, y)| wanted.matches(picture.color(x, y))).collect();
    let mut best: Option<(usize, Target)> = None;
    let mut piece = Vec::new();
    for start in 0..is_open.len() {
        if !std::mem::take(&mut is_open[start]) {
            continue;
        }
        piece.clear();
        piece.push(start);
        let mut next = 0;
        while let Some(&at) = piece.get(next) {
            next += 1;
            let (x, y) = (at % width, at / width);
            let around = [(x > 0, at.wrapping_sub(1)), (x + 1 < width, at + 1)];
            let around = around.into_iter().chain([(y > 0, at.wrapping_sub(width)), (y + 1 < height, at + width)]);
            for (is_inside, neighbour) in around {
                if is_inside && std::mem::take(&mut is_open[neighbour]) {
                    piece.push(neighbour);
                }
            }
        }
        if piece.len() < MIN_PIXELS || best.as_ref().is_some_and(|(size, _)| piece.len() <= *size) {
            continue;
        }
        let target = describe(&piece, width, area);
        if ignored.is_none_or(|ignored| !ignored.overlaps(target.place)) {
            best = Some((piece.len(), target));
        }
    }
    best.map(|(_, target)| target)
}

/// `piece` holds pixels by their number in the area, of which there is at least one.
fn describe(piece: &[usize], width: usize, area: Area) -> Target {
    let pixel = |at: &usize| ((at % width) as f64, (at / width) as f64);
    let (mut sum, mut from, mut to) = ((0.0, 0.0), (f64::MAX, f64::MAX), (0.0_f64, 0.0_f64));
    for (x, y) in piece.iter().map(pixel) {
        sum = (sum.0 + x, sum.1 + y);
        from = (from.0.min(x), from.1.min(y));
        to = (to.0.max(x), to.1.max(y));
    }
    let middle = Point2D::new(sum.0 / piece.len() as f64, sum.1 / piece.len() as f64);
    let points = piece.iter().map(pixel).map(|(x, y)| Point2D::new(x, y));
    let nearest = points.min_by(|a, b| a.distance(middle).total_cmp(&b.distance(middle))).unwrap_or(middle);
    let (left, top) = (f64::from(area.left), f64::from(area.top));
    Target {
        // The middle of the pixel.
        at: Point2D::new(left + nearest.x + 0.5, top + nearest.y + 0.5),
        place: Rect2D::new(left + from.0, top + from.1, to.0 - from.0 + 1.0, to.1 - from.1 + 1.0),
    }
}

/// Whether the area looks different, by more than a stray pixel.
pub(super) fn has_changed(before: &Picture, now: &Picture, area: Area, tolerance: u8) -> bool {
    let area = area.within(Area::of(before)).within(Area::of(now));
    let changed = area.pixels().filter(|(x, y)| !is_like(before.color(*x, *y), now.color(*x, *y), tolerance)).count();
    changed * 50 >= (area.width() * area.height()).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::{PixelOrder, RawPicture};

    const GREY: [u8; 3] = [60, 60, 60];
    const RED: [u8; 3] = [220, 30, 40];

    /// A grey picture of 200 x 100 with these rectangles on it.
    fn picture(parts: &[([u8; 3], Rect2D)]) -> Picture {
        let mut pixels = Vec::new();
        for (y, x) in (0..100).flat_map(|y| (0..200).map(move |x| (y, x))) {
            let at = Point2D::new(f64::from(x) + 0.5, f64::from(y) + 0.5);
            let [red, green, blue] = parts.iter().rev().find(|(_, place)| place.contains(at)).map_or(GREY, |(color, _)| *color);
            pixels.extend([blue, green, red, 0]);
        }
        let raw = RawPicture { width: 200, height: 100, stride: 800, order: PixelOrder::Bgrx, pixels: &pixels };
        Picture::new(raw, 0.0).unwrap()
    }

    fn find_red(picture: &Picture, ignored: Option<Rect2D>) -> Option<Target> {
        find(picture, Area::of(picture), Color::parse("red", None).unwrap(), ignored)
    }

    #[test]
    fn names_cover_the_shades_that_people_call_by_them() {
        let shades = [
            ("red", "#DC1E28"),
            ("orange", "#FF8C1A"),
            ("yellow", "#FFD21F"),
            ("green", "#2ECC40"),
            ("cyan", "#19D3E0"),
            ("blue", "#2F6FED"),
            ("purple", "#8E3FE0"),
            ("pink", "#FF4FB0"),
            ("white", "#FAFAFA"),
            ("black", "#101014"),
        ];
        for (name, _) in shades {
            let wanted = Color::parse(name, None).unwrap();
            for (other, shade) in shades {
                let Some(Color::Exact { rgb, .. }) = Color::parse(shade, None) else { panic!("{shade}") };
                assert_eq!(wanted.matches(rgb), name == other, "{name} and {shade}");
            }
            assert!(!wanted.matches([128, 130, 126]), "{name} and grey");
        }
        assert_eq!(Color::parse("#12", None), None);
        assert_eq!(Color::parse("reddish", None), None);
    }

    #[test]
    fn an_exact_colour_allows_for_the_tolerance_only() {
        let wanted = Color::parse("#646464", Some(10)).unwrap();
        assert!(wanted.matches([100, 110, 90]));
        assert!(!wanted.matches([100, 111, 90]));
    }

    #[test]
    fn the_largest_piece_is_found_and_not_the_middle_of_all() {
        let (small, large) = (Rect2D::new(10.0, 10.0, 10.0, 10.0), Rect2D::new(100.0, 40.0, 30.0, 20.0));
        let picture = picture(&[(RED, small), (RED, large)]);
        let found = find_red(&picture, None).unwrap();
        assert_eq!(found.place, large);
        assert!(found.at.distance(large.center()) <= 1.0, "{found:?}");
        assert_eq!(find_red(&picture, Some(large)).unwrap().place, small);
        let corner = Area::new(Rect2D::new(0.0, 0.0, 50.0, 50.0));
        assert_eq!(find(&picture, corner, Color::parse("red", None).unwrap(), None).unwrap().place, small);
    }

    #[test]
    fn a_click_on_a_ring_hits_the_ring() {
        let ring = Rect2D::new(50.0, 20.0, 40.0, 40.0);
        let picture = picture(&[(RED, ring), (GREY, Rect2D::new(60.0, 30.0, 20.0, 20.0))]);
        let found = find_red(&picture, None).unwrap();
        assert_eq!(picture.color(found.at.x as u32, found.at.y as u32), RED);
    }

    #[test]
    fn specks_and_places_outside_the_picture_hold_nothing() {
        let speck = picture(&[(RED, Rect2D::new(10.0, 10.0, 2.0, 2.0))]);
        assert_eq!(find_red(&speck, None), None);
        let outside = Area::new(Rect2D::new(500.0, 500.0, 10.0, 10.0));
        assert_eq!(find(&speck, outside, Color::parse("black", None).unwrap(), None), None);
        assert!(!has_changed(&speck, &picture(&[]), outside, 24));
    }

    #[test]
    fn a_change_counts_where_it_is() {
        let (before, now) = (picture(&[]), picture(&[(RED, Rect2D::new(100.0, 40.0, 10.0, 10.0))]));
        assert!(has_changed(&before, &now, Area::new(Rect2D::new(90.0, 30.0, 30.0, 30.0)), 24));
        assert!(!has_changed(&before, &now, Area::new(Rect2D::new(0.0, 0.0, 90.0, 90.0)), 24));
    }
}
