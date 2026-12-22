//! A made-up screen: a window with a tool bar, lines of text and a panel.

use cg_desktop::capture::{PixelOrder, RawPicture};

pub struct Canvas {
    pub width: u32,
    pub height: u32,
    pixels: Vec<u8>,
}

impl Canvas {
    pub fn screen(width: u32, height: u32) -> Self {
        let mut canvas = Self { width, height, pixels: vec![0; width as usize * height as usize * 4] };
        let (w, h) = (f64::from(width), f64::from(height));
        canvas.fill([0.0, 0.0, 1.0, 1.0], 40);
        canvas.fill([0.05, 0.05, 0.9, 0.85], 235);
        canvas.fill([0.05, 0.05, 0.9, 0.06], 205);
        canvas.fill([0.05, 0.11, 0.18, 0.79], 218);
        // Something like text: short dark strokes that a picture format has to work for.
        let (glyph_w, glyph_h) = ((w / 240.0).max(4.0), (h / 90.0).max(6.0));
        let mut seed = 7_u32;
        let mut y = h * 0.14;
        while y < h * 0.86 {
            let mut x = w * 0.25;
            while x < w * 0.9 {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                if !(seed >> 16).is_multiple_of(6) {
                    let tall = f64::from((seed >> 20) % 5 + 3) / 8.0;
                    canvas.fill([x / w, y / h, glyph_w * 0.45 / w, glyph_h * tall / h], 60 + (seed >> 24) as u8 % 50);
                }
                x += glyph_w;
            }
            y += glyph_h * 1.7;
        }
        canvas
    }

    /// Fills a part of the screen, given as shares of its size, with a shade of grey.
    pub fn fill(&mut self, [x, y, width, height]: [f64; 4], shade: u8) {
        let at = |share: f64, length: u32| ((share * f64::from(length)) as usize).min(length as usize);
        let (left, right) = (at(x, self.width), at(x + width, self.width));
        for row in at(y, self.height)..at(y + height, self.height) {
            let start = row * self.width as usize * 4;
            self.pixels[start + left * 4..start + right * 4].fill(shade);
        }
    }

    pub fn raw(&self) -> RawPicture<'_> {
        RawPicture {
            width: self.width,
            height: self.height,
            stride: self.width as usize * 4,
            order: PixelOrder::Bgrx,
            pixels: &self.pixels,
        }
    }
}
