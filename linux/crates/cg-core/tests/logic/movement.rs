use cg_core::models::Rect2D;
use cg_core::movement::{Axis, Movement, Shades};

const WIDTH: usize = 640;
const HEIGHT: usize = 400;
const PAGE: Rect2D = Rect2D { x: 128.0, y: 0.0, width: 512.0, height: 400.0 };

/// Lines of text, 12 pixels apart, with words of any shade.
fn text(seed: usize, along: usize, across: usize) -> u8 {
    let (line, word) = (along / 12, across / 40);
    let mixed = mix(((seed * 1_000 + word) as u64) << 32 | line as u64);
    if along % 12 < 7 && !mixed.is_multiple_of(4) { (mixed % 170) as u8 } else { 255 }
}

/// The last part of the SplitMix64 generator. A simpler one makes lines that nearly repeat.
fn mix(value: u64) -> u64 {
    let value = value.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    let value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    value ^ (value >> 31)
}

/// A page scrolled by `at`, next to a sidebar that stays.
fn page(at: usize) -> Shades {
    Shades::new(WIDTH, HEIGHT, |x, y| if x < 128 { text(1, y, x) } else { text(2, y + at, x) })
}

#[test]
fn a_scroll_is_measured_in_both_directions_beside_a_sidebar_that_stays() {
    let whole = Rect2D::new(0.0, 0.0, 640.0, 400.0);
    for by in [5, 20, 77, 200, 330] {
        for area in [PAGE, whole] {
            assert_eq!(page(1_000).movement(&page(1_000 + by), area, Axis::Vertical, false), Movement::Moved(by as f64), "{by}");
            assert_eq!(page(1_000 + by).movement(&page(1_000), area, Axis::Vertical, true), Movement::Moved(by as f64), "{by}");
        }
    }
}

#[test]
fn a_scroll_to_the_side_is_measured_too() {
    let table = |at: usize| Shades::new(WIDTH, HEIGHT, |x, y| text(3, x + at, y));
    let whole = Rect2D::new(0.0, 0.0, 640.0, 400.0);
    assert_eq!(table(0).movement(&table(90), whole, Axis::Horizontal, false), Movement::Moved(90.0));
}

#[test]
fn a_blinking_cursor_is_no_movement() {
    let cursor =
        Shades::new(WIDTH, HEIGHT, |x, y| if (300..302).contains(&x) && (100..116).contains(&y) { 0 } else { text(2, y, x) });
    let still = Shades::new(WIDTH, HEIGHT, |x, y| text(2, y, x));
    assert_eq!(still.movement(&still, PAGE, Axis::Vertical, false), Movement::Still);
    assert_eq!(still.movement(&cursor, PAGE, Axis::Vertical, false), Movement::Still);
}

#[test]
fn another_page_is_no_scroll() {
    let other = Shades::new(WIDTH, HEIGHT, |x, y| text(9, y * 5 / 4, x + 13));
    assert_eq!(page(0).movement(&other, PAGE, Axis::Vertical, false), Movement::Unsure);
}
