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
    /// and not covered, and has no part that was not read and could get the click instead.
    pub is_reachable: bool,
    /// Whether it is ticked or pressed in, for something that can be.
    pub is_on: Option<bool>,
}

/// How far, in points, a control can move without having moved. A border that appears with the keyboard focus
/// makes a browser round the places around it to another pixel, if a point is not a whole number of them.
const JITTER: f64 = 1.0;

impl Control {
    /// Whether a click that was meant for this one is right for `other`.
    pub fn is_same(&self, other: &Self) -> bool {
        let is_alike = self.role == other.role && self.label == other.label && self.is_reachable == other.is_reachable;
        is_alike && self.is_in_place_of(other)
    }

    fn is_in_place_of(&self, other: &Self) -> bool {
        let (Some(was), Some(is)) = (self.place, other.place) else { return self.place == other.place };
        let edges = |place: Rect2D| [place.min_x(), place.min_y(), place.max_x(), place.max_y()];
        edges(was).iter().zip(edges(is)).all(|(was, is)| (was - is).abs() <= JITTER)
    }

    fn takes_clicks(&self) -> bool {
        takes_clicks(&self.role)
    }

    /// Whether `name` means it.
    fn is_called(&self, (name, roles): &Reading) -> bool {
        roles.contains(&self.role.as_str()) && words(&self.label) == *name
    }
}

fn takes_clicks(role: &str) -> bool {
    TARGETS.contains(&role)
}

/// The named parts of the front window: all of them, or those that were read of a large one.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Controls {
    /// The window's own place, in global screen points.
    pub window: Rect2D,
    pub named: Vec<Control>,
    /// How many further parts the window is known to have. They were not read, and may have more inside.
    pub unread: usize,
    /// What is shown inside the window, if the application describes that apart from the window.
    pub page: Option<Page>,
    /// The parts of the window that scroll, as far as it tells, in global screen points.
    pub scroll_areas: Vec<Rect2D>,
    /// Whether a part of the window is a web page, also one without a name.
    pub shows_web: bool,
}

/// The content of a window whose application does not say where in the window it is. Some browsers draw
/// their window with one toolkit and the web page with another, and each describes only its own part.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Page {
    pub width: f64,
    pub height: f64,
    /// With places that count from the page's own corner.
    pub named: Vec<Control>,
    /// What has the keyboard on the page.
    pub focused: Option<Focused>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Focused {
    /// The same for as long as it exists, and nothing else has it.
    pub id: String,
    pub role: String,
    /// Whether it is ticked, for something that can be.
    pub is_on: Option<bool>,
    /// Counted from the page's own corner.
    pub place: Option<Rect2D>,
}

impl Focused {
    /// Whether it is something to click, and not only the page or an area of it.
    pub fn takes_clicks(&self) -> bool {
        takes_clicks(&self.role)
    }
}

/// Roles that a click works on.
const TARGETS: &[&str] = &[
    "button",
    "check box",
    "check menu item",
    "combo box",
    "entry",
    "link",
    "list item",
    "menu",
    "menu item",
    "page tab",
    "push button",
    "push button menu",
    "radio button",
    "radio menu item",
    "spin button",
    "text",
    "toggle button",
];

/// Roles of plain text.
const TEXTS: &[&str] = &["label", "static"];

/// Words that say what kind of control is meant, and the roles of that kind.
const KINDS: &[(&[&str], &[&str])] = &[
    (&["button", "boton"], &["button", "push button", "push button menu", "toggle button"]),
    (&["link", "enlace"], &["link"]),
    (&["tab", "pestana"], &["page tab"]),
    (&["checkbox", "casilla"], &["check box", "check menu item"]),
    (&["menu"], &["menu", "menu item", "push button menu"]),
    (&["field", "box", "bar", "campo"], WRITABLE),
];

/// Those of them that take text after a click.
const WRITABLE: &[&str] = &["entry", "text", "combo box", "spin button"];

const ARTICLES: &[&str] = &["the", "el", "la", "los", "las"];

/// What a name can mean: a label, and the roles that its control may have.
type Reading = (String, &'static [&'static str]);

impl Controls {
    /// What a click at this place reaches, if that is certain: the smallest named thing there that a click
    /// is for. Something smaller may only be its own text, which many web pages have as a part of a control.
    pub fn at(&self, point: Point2D) -> Option<&Control> {
        let area = |control: &Control| control.place.map_or(f64::INFINITY, size);
        let mut there: Vec<_> =
            self.named.iter().filter(|control| control.place.is_some_and(|place| place.contains(point))).collect();
        there.sort_by(|a, b| area(a).total_cmp(&area(b)));
        let target = there.iter().position(|control| control.takes_clicks())?;
        let (smaller, target) = (&there[..target], there[target]);
        // A text that no click reaches is behind it, such as one under an open menu.
        let is_its_text = |other: &&Control| {
            TEXTS.contains(&other.role.as_str()) && (!other.is_reachable || target.label.contains(other.label.trim()))
        };
        (target.is_reachable && smaller.iter().all(is_its_text)).then_some(target)
    }

    /// What has the keyboard on the page, if a click at this place can have reached it. The page is somewhere
    /// inside the window, which leaves only as much room as the window is larger.
    pub fn focused_near(&self, point: Point2D) -> Option<&Focused> {
        let page = self.page.as_ref()?;
        let place = page.focused.as_ref()?.place?;
        let (free_width, free_height) = (self.window.width - page.width, self.window.height - page.height);
        if free_width < -JITTER || free_height < -JITTER {
            return None;
        }
        let (x, y) = (self.window.x + place.x, self.window.y + place.y);
        let reach = Rect2D::new(x, y, place.width + free_width.max(0.0), place.height + free_height.max(0.0));
        reach.contains(point).then_some(page.focused.as_ref()?)
    }

    /// The innermost part that scrolls at this place.
    pub fn scroll_area_at(&self, at: Point2D) -> Option<Rect2D> {
        let there = self.scroll_areas.iter().filter(|area| area.contains(at));
        there.min_by(|a, b| size(**a).total_cmp(&size(**b))).copied()
    }

    /// A place where this part scrolls and nothing inside it does: its middle, if possible.
    pub fn spot_in(&self, area: Rect2D) -> Point2D {
        const PARTS: [f64; 5] = [0.5, 0.25, 0.75, 0.1, 0.9];
        let spots =
            PARTS.iter().flat_map(|y| PARTS.iter().map(move |x| Point2D::new(area.x + area.width * x, area.y + area.height * y)));
        let is_own = |spot: &Point2D| self.scroll_area_at(*spot).is_none_or(|there| there == area);
        spots.into_iter().find(is_own).unwrap_or(area.center())
    }

    /// The largest part that scrolls, or the window if it tells of none.
    pub fn scroll_area(&self) -> Rect2D {
        self.scroll_areas.iter().max_by(|a, b| size(**a).total_cmp(&size(**b))).copied().unwrap_or(self.window)
    }

    /// Whether nothing is missing.
    pub fn is_whole(&self) -> bool {
        self.unread == 0
    }

    /// Whether there is as much to click as on `other`, in the same places, whatever it is called.
    pub fn has_same_places(&self, other: &Self) -> bool {
        self.matches(other, |control, other| control.role == other.role && control.is_in_place_of(other))
    }

    /// Whether everything there is to click is the same on both, also what a page has at an unknown place.
    pub fn has_same_targets(&self, other: &Self) -> bool {
        self.matches(other, Control::is_same)
    }

    fn matches(&self, other: &Self, is_same: impl Fn(&Control, &Control) -> bool) -> bool {
        self.clickable().count() == other.clickable().count()
            && self.clickable().zip(other.clickable()).all(|(control, other)| is_same(control, other))
    }

    fn clickable(&self) -> impl Iterator<Item = &Control> {
        let page = self.page.iter().flat_map(|page| &page.named);
        self.named.iter().chain(page).filter(|control| control.takes_clicks())
    }

    /// Whether `control` is here as well, in the same place.
    pub fn has(&self, control: &Control) -> bool {
        self.named.iter().any(|other| other.is_same(control))
    }

    /// The one control called `name` that takes a click or a text, of those that `counts` lets count. A text
    /// field may be called more than that, such as "File name" for "Name": a text in the wrong one can be undone,
    /// while "Don't save" is not "Save". Unlike [`Self::only`] it can miss another one in a part that was not
    /// read, so `counts` should leave only what is expected.
    pub fn named(&self, name: &str, counts: impl Fn(&Control) -> bool) -> Option<&Control> {
        let readings = readings(name);
        let there = || self.named.iter().filter(|control| control.is_reachable && counts(control));
        let is_called = |control: &&Control| readings.iter().any(|reading| control.is_called(reading));
        only_one(there().filter(is_called)).unwrap_or_else(|| {
            let holds = |label: &str, name: &str| name.split(' ').all(|word| label.split(' ').any(|other| other == word));
            let is_field = |control: &&Control| {
                WRITABLE.contains(&control.role.as_str()) && readings.iter().any(|(name, _)| holds(&words(&control.label), name))
            };
            only_one(there().filter(is_field)).flatten()
        })
    }

    /// Whether the page has something of that name, whose place in the window nobody knows.
    pub fn is_on_page(&self, name: &str) -> bool {
        let readings = readings(name);
        let is_it = |control: &Control| readings.iter().any(|reading| control.is_called(reading));
        self.page.as_ref().is_some_and(|page| page.named.iter().any(is_it))
    }

    /// The one control called `name`. `None` if there is none that a click reaches, or if another
    /// control fits any reading of the name: which one is meant is not for this function to guess.
    /// `None` as well if a part is missing, since that may be such a control, and
    /// if there is a page, which can have one at an unknown place.
    pub fn only(&self, name: &str) -> Option<&Control> {
        if !self.is_whole() || self.page.is_some() {
            return None;
        }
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
        let mut targets = alike.iter().filter(|(control, _)| control.takes_clicks());
        let (Some((target, roles)), None) = (targets.next(), targets.next()) else { return None };
        let place = target.place.filter(|place| self.window.contains(place.center()))?;
        // The text inside a button and the group around it belong to it. A heading does not.
        let belongs = |other: &Control| other.place.is_some_and(|other| encloses(place, other) || encloses(other, place));
        let is_it = target.is_reachable && roles.contains(&target.role.as_str());
        (is_it && alike.iter().all(|(other, _)| belongs(other))).then_some(*target)
    }
}

/// `None` if there is none, and `Some(None)` if there are several.
fn only_one<T>(mut all: impl Iterator<Item = T>) -> Option<Option<T>> {
    all.next().map(|first| all.next().is_none().then_some(first))
}

/// "The Save button" can be called just that, or "Save button", or it is the button "Save".
fn readings(name: &str) -> Vec<Reading> {
    let said = words(name);
    let without_article = said.split_once(' ').filter(|(first, _)| ARTICLES.contains(first)).map(|(_, rest)| rest);
    let mut readings = Vec::new();
    for said in [Some(said.as_str()), without_article].into_iter().flatten() {
        readings.push((said.to_owned(), TARGETS));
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

fn size(area: Rect2D) -> f64 {
    area.width * area.height
}

fn encloses(outer: Rect2D, inner: Rect2D) -> bool {
    outer.contains(Point2D::new(inner.min_x(), inner.min_y())) && outer.contains(Point2D::new(inner.max_x(), inner.max_y()))
}
