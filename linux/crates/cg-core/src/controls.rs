//! The controls of the front window, and which one the user means by its label.

use crate::models::{Point2D, Rect2D};
use crate::text::fold_words;

/// Something in the window that has a name, as its accessibility data describes it.
#[derive(Debug, Clone, PartialEq)]
pub struct Control {
    /// The AT-SPI role, for example `push button`.
    pub role: String,
    pub label: String,
    /// Global screen points, if it says where it is.
    pub place: Option<Rect2D>,
}

/// Every named part of the front window. It is only made when none is missing, because a label
/// counts as unique only then.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Controls {
    /// The window's own place, in global screen points.
    pub window: Rect2D,
    pub named: Vec<Control>,
}

/// Roles that a click works on.
const CLICKABLE: &[&str] = &[
    "button",
    "check box",
    "check menu item",
    "link",
    "list item",
    "menu",
    "menu item",
    "page tab",
    "push button",
    "push button menu",
    "radio button",
    "radio menu item",
    "toggle button",
];

/// Words that say what kind of control is meant. "Save button" is the button "Save", unless the
/// window also has something called "Save button".
const KINDS: &[&str] = &["button", "link", "tab", "checkbox", "menu", "boton", "enlace", "pestana", "casilla"];

impl Controls {
    /// The one control called `name`. `None` if there is none, or if anything else has the same
    /// label: which one is meant is not for this function to guess.
    pub fn only(&self, name: &str) -> Option<&Control> {
        let said = fold_words(name);
        let without_kind = said.rsplit_once(' ').filter(|(_, kind)| KINDS.contains(kind)).map(|(rest, _)| rest);
        let is_meant = |label: &str| label == said || Some(label) == without_kind;
        let mut alike = Vec::new();
        for control in &self.named {
            let label = fold_words(&control.label);
            if !label.is_empty() && is_meant(&label) {
                alike.push(control);
            }
        }
        let mut clickable = alike.iter().filter(|control| CLICKABLE.contains(&control.role.as_str()));
        let (Some(target), None) = (clickable.next(), clickable.next()) else { return None };
        // The text inside a button and the group around it belong to it. A heading does not.
        let place = target.place.filter(|place| self.window.contains(place.center()))?;
        let belongs = |other: &Control| other.place.is_some_and(|other| encloses(place, other) || encloses(other, place));
        alike.iter().all(|other| belongs(other)).then_some(*target)
    }
}

fn encloses(outer: Rect2D, inner: Rect2D) -> bool {
    outer.contains(Point2D::new(inner.min_x(), inner.min_y())) && outer.contains(Point2D::new(inner.max_x(), inner.max_y()))
}
