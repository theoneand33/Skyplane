use cg_core::models::Rect2D;
use cg_desktop::capture::{Picture, PixelOrder, RawPicture};

/// Blue on the left and red on the right, with `gap` unused bytes after each row.
fn two_halves(width: u32, height: u32, gap: usize, order: PixelOrder) -> Vec<u8> {
    let (red, blue) = match order {
        PixelOrder::Rgbx => ([255, 0, 0, 0], [0, 0, 255, 0]),
        PixelOrder::Bgrx => ([0, 0, 255, 0], [255, 0, 0, 0]),
    };
    let row = || (0..width).flat_map(move |x| if x < width / 2 { blue } else { red }).chain(std::iter::repeat_n(255, gap));
    (0..height).flat_map(|_| row()).collect()
}

fn picture(width: u32, height: u32, gap: usize, order: PixelOrder) -> Picture {
    let pixels = two_halves(width, height, gap, order);
    let raw = RawPicture { width, height, stride: width as usize * 4 + gap, order, pixels: &pixels };
    Picture::new(raw, 0.0).unwrap()
}

#[test]
fn large_screens_shrink_and_small_ones_stay() {
    let large = picture(3840, 2160, 0, PixelOrder::Bgrx);
    assert_eq!((large.width, large.height), (1024, 576));
    let small = picture(800, 600, 0, PixelOrder::Bgrx);
    assert_eq!((small.width, small.height), (800, 600));
}

#[test]
fn colour_order_and_row_gaps_do_not_change_the_picture() {
    let plain = picture(1920, 1080, 0, PixelOrder::Rgbx);
    let other = picture(1920, 1080, 64, PixelOrder::Bgrx);
    assert_eq!(plain.hash(), other.hash());
    // Red is brighter than blue, and the middle one of the nine columns is half and half.
    assert_eq!(plain.hash(), 0x1818_1818_1818_1818);
    assert!(plain.jpeg() == other.jpeg(), "the pictures differ");
}

#[test]
fn incomplete_pixels_are_refused() {
    let pixels = vec![0; 100];
    let raw = RawPicture { width: 100, height: 100, stride: 400, order: PixelOrder::Bgrx, pixels: &pixels };
    assert!(Picture::new(raw, 0.0).is_none());
}

#[test]
fn what_nobody_told_about_is_seen_next_to_what_is_told() {
    const WIDTH: usize = 900;
    const HEIGHT: usize = 600;
    type Shade = fn(usize, usize) -> u8;
    let at = Rect2D::new;
    let window = at(0.0, 0.0, 900.0, 600.0);
    // One button in each ninth of the window.
    let buttons: Vec<_> = (0..9).map(|nth| at((nth % 3 * 300 + 10) as f64, (nth / 3 * 200 + 10) as f64, 80.0, 30.0)).collect();
    let seen = |put: &[(Rect2D, Shade)], told: &[Rect2D]| {
        let mut shades = vec![230; WIDTH * HEIGHT];
        for (place, shade) in put {
            for y in place.y as usize..place.max_y() as usize {
                (place.x as usize..place.max_x() as usize).for_each(|x| shades[y * WIDTH + x] = shade(x, y));
            }
        }
        let pixels: Vec<u8> = shades.into_iter().flat_map(|shade| [shade; 4]).collect();
        let raw = RawPicture {
            width: WIDTH as u32,
            height: HEIGHT as u32,
            stride: WIDTH * 4,
            order: PixelOrder::Rgbx,
            pixels: &pixels,
        };
        Picture::new(raw, 0.0).unwrap().shows_more(window, told)
    };
    let noise: Shade = |x, y| (x * 37 + y * 91) as u8;
    let dark: Shade = |_, _| 40;
    let image = at(130.0, 60.0, 60.0, 60.0);
    assert!(!seen(&[], &buttons), "nothing is there");
    assert!(seen(&[(image, noise)], &buttons), "an image next to a button");
    assert!(!seen(&[(image, noise)], &[&buttons[..], &[image]].concat()), "it is told about");
    assert!(
        seen(&[(at(120.0, 60.0, 150.0, 3.0), dark), (at(130.0, 70.0, 20.0, 20.0), noise)], &buttons[1..]),
        "in a part without a button"
    );
    let borders = [
        (at(0.0, 0.0, 200.0, 600.0), (|_, _| 180) as Shade),
        (at(0.0, 50.0, 900.0, 1.0), dark),
        (at(0.0, 65.0, 900.0, 1.0), dark),
    ];
    assert!(!seen(&borders, &buttons), "borders and backgrounds tell nothing");
}
