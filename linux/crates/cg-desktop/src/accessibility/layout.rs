use super::Element;
use cg_core::models::{Point2D, Rect2D};

/// Two sizes that differ by no more than this are the same one, rounded differently.
const ROUNDING: f64 = 1.5;

/// Turns the places that an application tells into those on the screen. It counts from the corner of its
/// surface, to which an invisible shadow around the window can belong. And Chromium counts a web page in
/// pixels of the screen, but everything around it in points.
pub struct Layout {
    /// How many of the application's units a point has, for each element.
    units: Vec<f64>,
    /// Where the window begins on its surface.
    inset: Point2D,
    /// Where the window begins on the screen.
    origin: Point2D,
}

impl Layout {
    /// `elements` still have the places that the application told, parents before their children, and
    /// `window` is where the compositor says that the window is.
    pub fn of(elements: &[Element], window: Rect2D) -> Self {
        let mut parents = vec![None; elements.len()];
        let mut units = vec![1.0; elements.len()];
        let mut is_in_page = vec![false; elements.len()];
        for (index, element) in elements.iter().enumerate() {
            if let Some(parent) = parents[index] {
                units[index] = units[parent];
                is_in_page[index] = is_in_page[parent];
            }
            // A page within a page counts like the one around it.
            if element.role.starts_with("document") && !is_in_page[index] {
                is_in_page[index] = true;
                let around = std::iter::successors(parents[index], |around: &usize| parents[*around]);
                let scale = around.filter_map(|around| scale(elements[around].place?, element.place?)).next();
                units[index] *= scale.unwrap_or(1.0);
            }
            element.children.iter().for_each(|child| parents[*child] = Some(index));
        }
        let fills =
            |place: &Rect2D| (place.width - window.width).abs() <= ROUNDING && (place.height - window.height).abs() <= ROUNDING;
        let inset = elements.iter().zip(&units).filter_map(|(element, unit)| Some(divided(element.place?, *unit))).find(fills);
        let inset = inset.map_or(Point2D::new(0.0, 0.0), |place| Point2D::new(place.x, place.y));
        Self { units, inset, origin: Point2D::new(window.x, window.y) }
    }

    /// Where something is that has `told` as its place and belongs to the element `index`.
    pub fn place(&self, index: usize, told: Rect2D) -> Rect2D {
        let place = divided(told, self.units[index]);
        let (x, y) = (place.x - self.inset.x + self.origin.x, place.y - self.inset.y + self.origin.y);
        Rect2D::new(x, y, place.width, place.height)
    }

    pub fn apply(&self, elements: &mut [Element]) {
        for (index, element) in elements.iter_mut().enumerate() {
            element.place = element.place.map(|told| self.place(index, told));
        }
    }
}

/// How much larger `page` is than what it fills, if it does and only its unit is a smaller one.
fn scale(around: Rect2D, page: Rect2D) -> Option<f64> {
    let scale = page.width / around.width;
    let is_near = |around: f64, page: f64| (page - around * scale).abs() <= ROUNDING * scale;
    let fills = is_near(around.x, page.x) && is_near(around.y, page.y) && is_near(around.height, page.height);
    // No page is larger than what is around it.
    (scale >= 1.0 && fills).then_some(scale)
}

fn divided(place: Rect2D, unit: f64) -> Rect2D {
    Rect2D::new(place.x / unit, place.y / unit, place.width / unit, place.height / unit)
}
