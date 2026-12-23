//! The controls of the front window, and which one the user means by its label.

use crate::models::{Point2D, Rect2D};
use crate::text::fold;

/// Something in the window that has a name, as its accessibility data describes it.
#[derive(Debug, Clone, PartialEq)]
pub struct Control {
    /// The AT-SPI role, for example `push button`.
    pub role: String,
    pub label: String,
    /// Global screen points, if it says where it is.
    pub place: Option<Rect2D>,
    /// Whether a click on the middle of it gets there: it is switched on, not scrolled out of view
    /// and not covered.
    pub is_reachable: bool,
}

impl Control {
    fn takes_clicks(&self) -> bool {
        let role = self.role.as_str();
        CLICKABLE.contains(&role) || WRITABLE.contains(&role)
    }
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

/// Words that say what kind of control is meant, and the roles of that kind.
const KINDS: &[(&[&str], &[&str])] = &[
    (&["button", "boton"], &["button", "push button", "push button menu", "toggle button"]),
    (&["link", "enlace"], &["link"]),
    (&["tab", "pestana"], &["page tab"]),
    (&["checkbox", "casilla"], &["check box", "check menu item"]),
    (&["menu"], &["menu", "menu item", "push button menu"]),
];

/// Roles that take text after a click.
const WRITABLE: &[&str] = &["entry", "text", "combo box", "spin button"];

const ARTICLES: &[&str] = &["the", "el", "la", "los", "las"];

/// What a name can mean: a label, and the roles that its control may have.
type Reading = (String, &'static [&'static str]);

impl Controls {
    /// What a click at this place reaches, if that is certain: the smallest named thing there, and
    /// something that a click is for.
    pub fn at(&self, point: Point2D) -> Option<&Control> {
        let area = |control: &Control| control.place.map_or(f64::INFINITY, |place| place.width * place.height);
        let there = self.named.iter().filter(|control| control.place.is_some_and(|place| place.contains(point)));
        let target = there.min_by(|a, b| area(a).total_cmp(&area(b)))?;
        (target.is_reachable && target.takes_clicks()).then_some(target)
    }

    /// What there is to click, and where, whatever it is called.
    pub fn places(&self) -> impl Iterator<Item = (&str, Option<Rect2D>)> {
        self.named.iter().filter(|control| control.takes_clicks()).map(|control| (control.role.as_str(), control.place))
    }

    /// The one control called `name`. `None` if there is none that a click reaches, or if another
    /// control fits any reading of the name: which one is meant is not for this function to guess.
    pub fn only(&self, name: &str) -> Option<&Control> {
        let readings = readings(name);
        let alike: Vec<_> = self
            .named
            .iter()
            .filter_map(|control| {
                let label = words(&control.label);
                let (_, roles) = readings.iter().find(|(reading, _)| *reading == label)?;
                Some((control, *roles))
            })
            .collect();
        let mut clickable = alike.iter().filter(|(control, _)| CLICKABLE.contains(&control.role.as_str()));
        let (Some((target, roles)), None) = (clickable.next(), clickable.next()) else { return None };
        let place = target.place.filter(|place| self.window.contains(place.center()))?;
        // The text inside a button and the group around it belong to it. A heading does not.
        let belongs = |other: &Control| other.place.is_some_and(|other| encloses(place, other) || encloses(other, place));
        let is_it = target.is_reachable && roles.contains(&target.role.as_str());
        (is_it && alike.iter().all(|(other, _)| belongs(other))).then_some(*target)
    }
}

/// "The Save button" can be called just that, or "Save button", or it is the button "Save".
fn readings(name: &str) -> Vec<Reading> {
    let said = words(name);
    let without_article = said.split_once(' ').filter(|(first, _)| ARTICLES.contains(first)).map(|(_, rest)| rest);
    let mut readings = Vec::new();
    for said in [Some(said.as_str()), without_article].into_iter().flatten() {
        readings.push((said.to_owned(), CLICKABLE));
        let before = said.split_once(' ').map(|(kind, rest)| (kind, rest.strip_prefix("de ").unwrap_or(rest)));
        let after = said.rsplit_once(' ').map(|(rest, kind)| (kind, rest));
        for (kind, rest) in [before, after].into_iter().flatten() {
            if let Some((_, roles)) = KINDS.iter().find(|(words, _)| words.contains(&kind)) {
                readings.push((rest.to_owned(), roles));
            }
        }
    }
    readings.retain(|(reading, _)| !reading.is_empty());
    readings
}

/// The words of a label without accents, capitals and punctuation. Signs stay: "C" is not "C++".
fn words(text: &str) -> String {
    let is_part = |c: char| c.is_alphanumeric() || "+#*%&/@$€£=<>|~^\\".contains(c);
    fold(text).split(|c: char| !is_part(c)).filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" ")
}

fn encloses(outer: Rect2D, inner: Rect2D) -> bool {
    outer.contains(Point2D::new(inner.min_x(), inner.min_y())) && outer.contains(Point2D::new(inner.max_x(), inner.max_y()))
}
