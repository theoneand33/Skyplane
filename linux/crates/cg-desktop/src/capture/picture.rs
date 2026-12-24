use cg_core::coordinates::difference_hash;
use cg_core::models::Rect2D;
use cg_core::movement::Shades;
use fast_image_resize::images::{Image, ImageRef};
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
use jpeg_encoder::{ColorType, Encoder};
use std::borrow::Cow;

/// Wide enough to read a screen and small enough to send at every step.
const MAX_WIDTH: u32 = 1024;
const JPEG_QUALITY: u8 = 60;

/// The order of the colours in memory. The fourth byte of a pixel has no meaning.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelOrder {
    Rgbx,
    Bgrx,
}

/// The screen's own pixels, four bytes each.
#[derive(Debug, Clone, Copy)]
pub struct RawPicture<'a> {
    pub width: u32,
    pub height: u32,
    /// Bytes from one row to the next.
    pub stride: usize,
    pub order: PixelOrder,
    pub pixels: &'a [u8],
}

/// The screen, made small enough for the model.
#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// On [`cg_core::clock::monotonic_ms`].
    pub taken_at: f64,
    order: PixelOrder,
    pixels: Vec<u8>,
}

impl Picture {
    /// `None` if the pixels do not fill the size.
    pub fn new(raw: RawPicture<'_>, taken_at: f64) -> Option<Self> {
        let RawPicture { width, height, stride, order, pixels } = raw;
        let (row, rows) = (width as usize * 4, height as usize);
        let pixels = match stride.checked_sub(row)? {
            0 => Cow::Borrowed(pixels.get(..row * rows)?),
            // The unused end of each row would bleed into the edge of the smaller picture.
            _ => Cow::Owned(pixels.get(..stride * rows)?.chunks(stride).flat_map(|line| &line[..row]).copied().collect()),
        };
        let source = ImageRef::new(width, height, &pixels, PixelType::U8x4).ok()?;
        let small_width = width.min(MAX_WIDTH);
        let small_height = (f64::from(small_width) * f64::from(height) / f64::from(width)).round().max(1.0) as u32;
        let mut small = Image::new(small_width, small_height, PixelType::U8x4);
        let options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Bilinear)).use_alpha(false);
        Resizer::new().resize(&source, &mut small, &options).ok()?;
        Some(Self { width: small_width, height: small_height, taken_at, order, pixels: small.into_vec() })
    }

    pub fn jpeg(&self) -> Vec<u8> {
        let mut jpeg = Vec::new();
        let colors = match self.order {
            PixelOrder::Rgbx => ColorType::Rgba,
            PixelOrder::Bgrx => ColorType::Bgra,
        };
        let size = |length: u32| u16::try_from(length).expect("a picture is at most 1024 wide and a screen is no ribbon");
        let encoder = Encoder::new(&mut jpeg, JPEG_QUALITY);
        encoder.encode(&self.pixels, size(self.width), size(self.height), colors).expect("memory takes every picture");
        jpeg
    }

    /// Red, green and blue of one pixel, which must be in the picture.
    pub fn color(&self, x: u32, y: u32) -> [u8; 3] {
        let at = (y * self.width + x) as usize * 4;
        self.rgb(&self.pixels[at..at + 4])
    }

    fn rgb(&self, pixel: &[u8]) -> [u8; 3] {
        match self.order {
            PixelOrder::Rgbx => [pixel[0], pixel[1], pixel[2]],
            PixelOrder::Bgrx => [pixel[2], pixel[1], pixel[0]],
        }
    }

    /// A fingerprint that small changes barely alter.
    pub fn hash(&self) -> u64 {
        let mut luma = [0; 72];
        for (index, cell) in luma.iter_mut().enumerate() {
            let (column, row) = (index as u32 % 9, index as u32 / 9);
            *cell = self.brightness(span(column, 9, self.width), span(row, 8, self.height));
        }
        difference_hash(&luma)
    }

    /// What tells how far this and a later picture were scrolled apart.
    pub fn shades(&self) -> Shades {
        Shades::new(self.width as usize, self.height as usize, |x, y| {
            let at = (y * self.width as usize + x) * 4;
            luma(self.rgb(&self.pixels[at..at + 4]))
        })
    }

    /// Whether `part` of the picture shows nothing but one shade. A few pixels may differ, such as those of a border.
    pub fn is_plain(&self, part: Rect2D) -> bool {
        const TOLERANCE: usize = 6;
        const MOST_OTHERS: usize = 500;
        let within = |from: f64, to: f64, length: u32| from.clamp(0.0, length.into()) as u32..to.clamp(0.0, length.into()) as u32;
        let (columns, rows) = (within(part.min_x(), part.max_x(), self.width), within(part.min_y(), part.max_y(), self.height));
        let mut counts = [0_usize; 256];
        for row in rows {
            columns.clone().for_each(|column| counts[usize::from(luma(self.color(column, row)))] += 1);
        }
        let all: usize = counts.iter().sum();
        let main = counts.iter().enumerate().max_by_key(|(_, count)| **count).map_or(0, |(shade, _)| shade);
        let alike: usize = counts[main.saturating_sub(TOLERANCE)..=(main + TOLERANCE).min(255)].iter().sum();
        all > 0 && (all - alike) * MOST_OTHERS <= all
    }

    /// The mean brightness of a part of the picture.
    fn brightness(&self, columns: std::ops::Range<u32>, rows: std::ops::Range<u32>) -> u8 {
        let (mut sum, mut count) = (0_u64, 0_u64);
        for row in rows {
            let at = |column: u32| (row * self.width + column) as usize * 4;
            for pixel in self.pixels[at(columns.start)..at(columns.end)].as_chunks::<4>().0 {
                let [red, green, blue] = self.rgb(pixel).map(u64::from);
                sum += 299 * red + 587 * green + 114 * blue;
                count += 1000;
            }
        }
        (sum / count.max(1)) as u8
    }
}

fn luma(color: [u8; 3]) -> u8 {
    let [red, green, blue] = color.map(u32::from);
    ((299 * red + 587 * green + 114 * blue) / 1_000) as u8
}

/// The pixels in part `index` of `parts`, at least one.
fn span(index: u32, parts: u32, length: u32) -> std::ops::Range<u32> {
    let start = (index * length / parts).min(length - 1);
    start..((index + 1) * length / parts).max(start + 1)
}
