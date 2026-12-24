//! Maps captured image pixels to the screen, and compares frames by their visual hash.

use crate::models::{DisplayDescriptor, Point2D, Rect2D, ScreenFrame};

/// The captured image and the display it shows.
#[derive(Debug, Clone, Copy)]
pub struct ImageMapping<'a> {
    pub image_width: u32,
    pub image_height: u32,
    pub display: &'a DisplayDescriptor,
}

impl<'a> From<&'a ScreenFrame> for ImageMapping<'a> {
    fn from(frame: &'a ScreenFrame) -> Self {
        Self { image_width: frame.image_width, image_height: frame.image_height, display: &frame.display }
    }
}

impl ImageMapping<'_> {
    /// Converts an image pixel to a global screen point, kept inside the display. An empty image
    /// maps to the display's origin.
    pub fn to_screen(&self, pixel: Point2D) -> Point2D {
        let local = self.to_display(Point2D::new(
            pixel.x.min(f64::from(self.image_width) - 1.0),
            pixel.y.min(f64::from(self.image_height) - 1.0),
        ));
        Point2D::new(self.display.bounds.x + local.x, self.display.bounds.y + local.y)
    }

    /// How many screen points a pixel is wide and high.
    pub fn scale(&self) -> (f64, f64) {
        if self.is_empty() {
            return (1.0, 1.0);
        }
        let bounds = self.display.bounds;
        (bounds.width / f64::from(self.image_width), bounds.height / f64::from(self.image_height))
    }

    /// The reverse of [`Self::to_screen`]. `None` for a point the image does not show.
    pub fn from_screen(&self, point: Point2D) -> Option<Point2D> {
        let bounds = self.display.bounds;
        (!self.is_empty() && bounds.contains(point)).then(|| {
            Point2D::new(
                (point.x - bounds.x) / bounds.width * f64::from(self.image_width),
                (point.y - bounds.y) / bounds.height * f64::from(self.image_height),
            )
        })
    }

    /// Where the image shows a rectangle of the screen. `None` if the middle of it is not shown.
    pub fn rect_from_screen(&self, rect: Rect2D) -> Option<Rect2D> {
        let center = self.from_screen(rect.center())?;
        let width = rect.width / self.display.bounds.width * f64::from(self.image_width);
        let height = rect.height / self.display.bounds.height * f64::from(self.image_height);
        Some(Rect2D::new(center.x - width / 2.0, center.y - height / 2.0, width, height))
    }

    /// Converts an image pixel to a point relative to the display's top left corner, for overlays.
    pub fn to_display(&self, pixel: Point2D) -> Point2D {
        let axis = |value: f64, pixels: u32, length: f64| {
            if self.is_empty() { 0.0 } else { value.min(f64::from(pixels)).max(0.0) / f64::from(pixels) * length }
        };
        Point2D::new(
            axis(pixel.x, self.image_width, self.display.bounds.width),
            axis(pixel.y, self.image_height, self.display.bounds.height),
        )
    }

    /// Converts an image rectangle to a rectangle relative to the display's top left corner.
    pub fn rect_to_display(&self, rect: Rect2D) -> Rect2D {
        if self.is_empty() {
            return Rect2D::default();
        }
        let sx = self.display.bounds.width / f64::from(self.image_width);
        let sy = self.display.bounds.height / f64::from(self.image_height);
        Rect2D::new(rect.x * sx, rect.y * sy, rect.width * sx, rect.height * sy)
    }

    fn is_empty(&self) -> bool {
        self.image_width == 0 || self.image_height == 0
    }
}

/// Number of differing bits between two frame hashes: 0 is identical, 64 is completely different.
pub fn hash_distance(a: u64, b: u64) -> u32 {
    (a ^ b).count_ones()
}

/// 64-bit difference hash of a 9x8 greyscale thumbnail.
pub fn difference_hash(luma_9x8: &[u8; 72]) -> u64 {
    let mut hash = 0;
    for row in 0..8 {
        for col in 0..8 {
            let at = row * 9 + col;
            if luma_9x8[at] < luma_9x8[at + 1] {
                hash |= 1 << (row * 8 + col);
            }
        }
    }
    hash
}
