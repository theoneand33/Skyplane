use cg_core::controls::Control;
use cg_core::coordinates::ImageMapping;
use cg_core::models::Rect2D;
use cg_core::text::{one_line, shown_value};

const MAX_LINES: usize = 65;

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

/// How many dialogs and menus are open. The entries of a menu bar count as well, but they are always there.
pub fn popups(elements: &[Element]) -> usize {
    const POPUPS: &[&str] = &["alert", "color chooser", "dialog", "file chooser", "font chooser", "menu", "popup menu"];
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

/// Whether one of them is a web page. Windows does not tell those from other documents.
pub fn shows_web(elements: &[Element]) -> bool {
    elements.iter().any(|element| element.role == "document web")
}

/// Everything with a name, except password fields.
pub fn named(elements: &[Element]) -> Vec<Control> {
    let is_named = |element: &&Element| element.role != "password text" && !element.label.trim().is_empty();
    let mut parents = vec![None; elements.len()];
    for (index, element) in elements.iter().enumerate() {
        element.children.iter().for_each(|child| parents[*child] = Some(index));
    }
    let control = |(index, element): (usize, &Element)| Control {
        role: element.role.clone(),
        label: element.label.clone(),
        place: element.place,
        is_reachable: !element.is_disabled && is_in_reach(elements, &parents, index),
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
fn is_in_reach(elements: &[Element], parents: &[Option<usize>], index: usize) -> bool {
    let Some(middle) = elements[index].place.map(|place| place.center()) else { return false };
    let is_inside = |outer: usize, inner: usize| {
        std::iter::successors(Some(inner), |inner: &usize| parents[*inner]).any(|around| around == outer)
    };
    elements.iter().enumerate().all(|(other, element)| {
        let is_there = element.place.is_none_or(|place| place.contains(middle));
        if is_inside(other, index) {
            is_there
        } else {
            element.place.is_none() || !is_there || is_inside(index, other) || is_empty_panel(element)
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
    let (label, value) = (one_line(&element.label, 60), one_line(&element.value, 50));
    let is_shown = !CONTAINERS.contains(&element.role.as_str()) && !(label.is_empty() && value.is_empty());
    if is_shown {
        let mut line = format!("{}[{}] {}", "  ".repeat(depth.min(4)), lines.len(), element.role);
        if !label.is_empty() {
            line += &format!(" \"{label}\"");
        }
        if !value.is_empty() && value != label {
            line += &format!(" {}", shown_value(&value));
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
