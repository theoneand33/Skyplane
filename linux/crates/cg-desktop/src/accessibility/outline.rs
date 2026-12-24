use cg_core::controls::Control;
use cg_core::coordinates::ImageMapping;
use cg_core::models::Rect2D;
use cg_core::text::{shortened, shown_value};

const MAX_LINES: usize = 250;

/// Containers that only arrange others.
const CONTAINERS: &[&str] = &[
    "application",
    "filler",
    "grouping",
    "invalid",
    "layered pane",
    "panel",
    "redundant object",
    "root pane",
    "scroll pane",
    "section",
    "separator",
    "split pane",
    "unknown",
    "viewport",
];

/// A control, with its children as places in the same list.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Element {
    /// The AT-SPI role, for example `push button`.
    pub role: String,
    pub label: String,
    pub value: String,
    /// Global screen points.
    pub place: Option<Rect2D>,
    pub is_disabled: bool,
    /// It says that it gets the keys.
    pub has_focus: bool,
    pub children: Vec<usize>,
    /// It says that it scrolls. Not every system tells, and then the role does.
    pub scrolls: bool,
    /// It has parts that were not read.
    pub is_cut: bool,
}

/// Lists the controls below the first element, the way the model sees them:
/// `[3] push button "Save" @(120,45 80x24)`. That is the middle and the size in `picture`, so the
/// model can click there as it is.
pub fn outline(elements: &[Element], picture: ImageMapping<'_>) -> String {
    let mut lines = Vec::new();
    if !elements.is_empty() {
        describe(elements, picture, 0, 0, &mut lines);
    }
    lines.join("\n")
}

/// Whether an element has a line of its own.
fn is_shown(element: &Element) -> bool {
    let is_blank = |text: &str| text.trim().is_empty();
    !CONTAINERS.contains(&element.role.as_str()) && !(is_blank(&element.label) && is_blank(&element.value))
}

/// The ninths of the `window` that the outline tells nothing about. Something can be there that does not describe
/// itself, such as a drawing or a web page. `None` if the outline is not complete.
pub fn untold(elements: &[Element], window: Rect2D) -> Option<Vec<Rect2D>> {
    /// What tells of its own content, however large it is. An empty list would be empty in the picture as well.
    const CONTENT: &[&str] = &["entry", "label", "list", "list box", "paragraph", "table", "text", "tree", "tree table"];
    /// Its name does not tell what is in it.
    const PICTURES: &[&str] = &["canvas", "drawing area", "image"];
    const SIDE: usize = 3;
    let ninth = |column: usize, row: usize| {
        let (width, height) = (window.width / SIDE as f64, window.height / SIDE as f64);
        Rect2D::new(window.x + column as f64 * width, window.y + row as f64 * height, width, height)
    };
    let most = window.width * window.height / (SIDE * SIDE) as f64;
    let tells = |element: &&Element| {
        let is_content = CONTENT.contains(&element.role.as_str());
        is_content && !(element.children.is_empty() && !is_shown(element))
            || is_shown(element)
                && !PICTURES.contains(&element.role.as_str())
                && element.place.is_some_and(|place| place.width * place.height <= most)
    };
    let places: Vec<Rect2D> = elements.iter().skip(1).filter(tells).filter_map(|element| element.place).collect();
    let is_complete = elements.iter().filter(|element| is_shown(element)).count() <= MAX_LINES
        // A password field is left out of the outline.
        && !elements.iter().any(|element| element.is_cut || element.role == "password text");
    let ninths = (0..SIDE * SIDE).map(|at| ninth(at % SIDE, at / SIDE));
    is_complete.then(|| ninths.filter(|ninth| !places.iter().any(|place| place.overlaps(*ninth))).collect())
}

/// What opens over the rest of the window.
const POPUPS: &[&str] = &["alert", "color chooser", "dialog", "file chooser", "font chooser", "menu", "popup menu"];

/// How many dialogs and menus are open. The entries of a menu bar count as well, but they are always there.
pub fn popups(elements: &[Element]) -> usize {
    count(elements, POPUPS)
}

/// How many lists there are, such as one of suggestions under a text field.
pub fn lists(elements: &[Element]) -> usize {
    count(elements, &["list", "list box", "table", "tree", "tree table"])
}

fn count(elements: &[Element], roles: &[&str]) -> usize {
    elements.iter().filter(|element| roles.contains(&element.role.as_str())).count()
}

/// The parts of the `window` that scroll, as much of each as is in it.
pub fn scroll_areas(elements: &[Element], window: Rect2D) -> Vec<Rect2D> {
    const PANES: &[&str] = &["document frame", "document web", "scroll pane"];
    // In some toolkits these scroll by themselves, in others the pane around them does.
    const LISTS: &[&str] = &["list", "list box", "table", "text", "tree", "tree table"];
    // Smaller ones are fields and bars.
    const LEAST: f64 = 80.0;
    let is_pane = |element: &Element| element.scrolls || PANES.contains(&element.role.as_str());
    let mut is_inside = vec![false; elements.len()];
    let mut areas: Vec<Rect2D> = Vec::new();
    // Every element comes before what is in it.
    for (index, element) in elements.iter().enumerate() {
        for child in &element.children {
            is_inside[*child] = is_inside[index] || is_pane(element);
        }
        let scrolls = is_pane(element) || (!is_inside[index] && LISTS.contains(&element.role.as_str()));
        let Some(place) = element.place.filter(|_| scrolls) else { continue };
        let (x, y) = (place.min_x().max(window.min_x()), place.min_y().max(window.min_y()));
        let area = Rect2D::new(x, y, place.max_x().min(window.max_x()) - x, place.max_y().min(window.max_y()) - y);
        if area.width >= LEAST && area.height >= LEAST && !areas.contains(&area) {
            areas.push(area);
        }
    }
    areas
}

/// Everything with a name, except password fields.
pub fn named(elements: &[Element]) -> Vec<Control> {
    let is_named = |element: &&Element| element.role != "password text" && !element.label.trim().is_empty();
    let mut parents = vec![None; elements.len()];
    for (index, element) in elements.iter().enumerate() {
        element.children.iter().for_each(|child| parents[*child] = Some(index));
    }
    let popups: Vec<usize> = (0..elements.len()).filter(|at| POPUPS.contains(&elements[*at].role.as_str())).collect();
    let control = |(index, element): (usize, &Element)| Control {
        role: element.role.clone(),
        label: element.label.clone(),
        place: element.place,
        is_reachable: !element.is_disabled && is_in_reach(elements, &parents, &popups, index),
        is_on: is_on(element),
    };
    elements.iter().enumerate().filter(|(_, element)| is_named(element)).map(control).collect()
}

fn is_on(element: &Element) -> Option<bool> {
    const SWITCHES: &[&str] = &["check box", "check menu item", "radio button", "toggle button"];
    match element.value.as_str() {
        _ if !SWITCHES.contains(&element.role.as_str()) => None,
        "on" => Some(true),
        "off" => Some(false),
        _ => None,
    }
}

/// Whether the middle of an element lies within everything around it, and under nothing else. The
/// data does not say what is on top, so whatever else is there counts as covering it, and so do unread
/// parts inside it.
fn is_in_reach(elements: &[Element], parents: &[Option<usize>], popups: &[usize], index: usize) -> bool {
    let Some(middle) = elements[index].place.map(|place| place.center()) else { return false };
    let is_inside = |outer: usize, inner: usize| {
        std::iter::successors(Some(inner), |inner: &usize| parents[*inner]).any(|around| around == outer)
    };
    // In a dialog or menu that `other` is not in, while `other` is in none that this one is not in.
    let is_over = |other: usize| {
        popups.iter().any(|popup| *popup != index && is_inside(*popup, index) && !is_inside(*popup, other))
            && popups.iter().all(|popup| !is_inside(*popup, other) || is_inside(*popup, index))
    };
    elements.iter().enumerate().all(|(other, element)| {
        let is_there = element.place.is_none_or(|place| place.contains(middle));
        if is_inside(other, index) {
            is_there
        } else {
            element.place.is_none() || !is_there || is_inside(index, other) || is_empty_panel(element) || is_over(other)
        }
    }) && !elements.iter().enumerate().any(|(other, element)| element.is_cut && is_inside(index, other))
}

/// Whether clicks go through. On Linux, Electron lays such a panel over every window, and what a web page lays
/// over itself has another role. On macOS both are the same.
fn is_empty_panel(element: &Element) -> bool {
    cfg!(target_os = "linux")
        && element.role == "panel"
        && element.label.trim().is_empty()
        && element.children.is_empty()
        && !element.is_cut
}

fn describe(elements: &[Element], picture: ImageMapping<'_>, index: usize, depth: usize, lines: &mut Vec<String>) {
    let element = &elements[index];
    // A password field is not even mentioned.
    if lines.len() >= MAX_LINES || element.role == "password text" {
        return;
    }
    let (label, value) = (shortened(&element.label, 60), shortened(&element.value, 50));
    let is_shown = is_shown(element);
    if is_shown {
        let mut line = format!("{}[{}] {}", "  ".repeat(depth.min(4)), lines.len(), element.role);
        if !label.is_empty() {
            line += &format!(" \"{label}\"");
        }
        if !value.is_empty() && value != label {
            line += &format!(" {}", shown_value(&element.value));
        }
        if element.has_focus {
            line += " focused";
        }
        if element.is_disabled {
            line += " disabled";
        }
        if let Some(place) = element.place.and_then(|place| picture.rect_from_screen(place)) {
            let middle = place.center();
            line += &format!(" @({:.0},{:.0} {:.0}x{:.0})", middle.x, middle.y, place.width, place.height);
        }
        lines.push(line);
    }
    for child in &element.children {
        describe(elements, picture, *child, depth + usize::from(is_shown), lines);
    }
}
