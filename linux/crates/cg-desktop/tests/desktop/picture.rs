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
