#![allow(unsafe_code)]

mod element;

pub(crate) use element::AxElement;

use super::{
    Element, Inspector, MAX_CHILDREN, MAX_DEPTH, MAX_ELEMENTS, Outline, lists, named, outline, popups, scroll_areas, shows_web,
    told,
};
use crate::windows::Window;
use async_trait::async_trait;
use cg_core::controls::Controls;
use cg_core::coordinates::ImageMapping;
use cg_core::models::{Field, Rect2D};
use cg_core::safety::fields::{is_credential, is_embedded_terminal};
use std::collections::HashSet;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// A slow application must not hold up the model.
const OUTLINE_LIMIT: Duration = Duration::from_millis(400);

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    safe fn IsSecureEventInputEnabled() -> u8;
}

/// Reads windows through the Accessibility API.
#[derive(Default)]
pub struct Ax {
    /// The processes that were asked to describe themselves.
    asked: Mutex<HashSet<u32>>,
}

impl Ax {
    /// Applications made with Electron describe themselves only once asked to.
    fn ask(&self, pid: u32) {
        if self.asked.lock().unwrap_or_else(PoisonError::into_inner).insert(pid) {
            AxElement::application(pid).switch_on("AXManualAccessibility");
        }
    }
}

#[async_trait]
impl Inspector for Ax {
    /// Most password fields, on web pages too, keep the keys from other programs while they have them. The
    /// others say what they are.
    async fn password_has_focus(&self) -> bool {
        let is_password = || {
            let focused = AxElement::focused().and_then(|focused| focused.values(&["AXRole", "AXSubrole"]));
            let text = |index| focused.as_ref().and_then(|values| values.string(index)).unwrap_or_default();
            AxElement::is_password(&text(0), &text(1))
        };
        IsSecureEventInputEnabled() != 0 || tokio::task::spawn_blocking(is_password).await.unwrap_or(true)
    }

    async fn outline(&self, window: &Window, picture: ImageMapping<'_>) -> Outline {
        let (Some(pid), Some(content)) = (window.pid, window.content) else { return Outline::default() };
        self.ask(pid);
        // What was read until then would look like a change of the window at the next frame.
        let read = tokio::task::spawn_blocking(move || {
            let until = Instant::now() + OUTLINE_LIMIT;
            let (elements, unread) = read(pid, content, until)?;
            let field = if Instant::now() < until { field(pid, content) } else { None };
            Some((elements, unread, field))
        });
        let Some((elements, unread, field)) = read.await.ok().flatten() else { return Outline::default() };
        let controls = Some(Controls {
            window: content,
            named: named(&elements),
            unread,
            page: None,
            scroll_areas: scroll_areas(&elements, content),
            shows_web: shows_web(&elements),
        });
        Outline {
            text: outline(&elements, picture),
            told: told(&elements, content).filter(|_| unread == 0),
            controls,
            popups: popups(&elements),
            lists: lists(&elements),
            field,
        }
    }
}

/// The window of the process `pid` at `place`, or its menu, with its visible controls. Also returns how
/// many more there are, as far as is known. `None` when it took too long or is not there.
fn read(pid: u32, place: Rect2D, until: Instant) -> Option<(Vec<Element>, usize)> {
    let app = AxElement::application(pid);
    let window = window_at(&app, place)?;
    let mut elements = vec![Element { role: "application".into(), ..Element::default() }];
    let mut unread = 0;
    let mut level: Vec<Found> = Vec::new();
    let menu = |object| Found { parent: 0, object, within: None, has_parts: true };
    let bar = app.element("AXMenuBar").map(|bar| bar.elements("AXChildren")).unwrap_or_default();
    // The first of them, the menu with the apple, leads out of the application.
    for item in bar.into_iter().skip(1) {
        // A closed menu is listed as well, but only an open one is on the screen.
        let open = item.values(&["AXSelected", "AXChildren"]).filter(|item| item.flag(0) == Some(true));
        level.extend(open.into_iter().flat_map(|item| item.elements(1)).map(menu));
        level.push(Found { parent: 0, object: item, within: None, has_parts: false });
    }
    let shown = app.elements("AXChildren").into_iter().filter(|child| child.string("AXRole").as_deref() == Some("AXMenu"));
    level.extend(shown.map(menu));
    level.push(Found { parent: 0, object: window, within: Some(place), has_parts: true });
    for _ in 0..MAX_DEPTH {
        let mut next = Vec::new();
        for found in level {
            if Instant::now() > until {
                return None;
            }
            if elements.len() >= MAX_ELEMENTS {
                unread += 1;
                elements[found.parent].is_cut = true;
                continue;
            }
            let Some((element, children)) = describe(&found.object) else {
                unread += 1;
                elements[found.parent].is_cut = true;
                continue;
            };
            let is_there = |within: Rect2D| element.place.is_none_or(|place| place.overlaps(within));
            // Lists have parts that are scrolled out of the window.
            if !found.within.is_none_or(is_there) {
                continue;
            }
            let index = elements.len();
            elements.push(element);
            elements[found.parent].children.push(index);
            if found.has_parts {
                unread += children.len().saturating_sub(MAX_CHILDREN);
                elements[index].is_cut = children.len() > MAX_CHILDREN;
                let children = children.into_iter().take(MAX_CHILDREN);
                next.extend(children.map(|object| Found { parent: index, object, within: found.within, has_parts: true }));
            }
        }
        level = next;
        if level.is_empty() {
            break;
        }
    }
    for found in &level {
        elements[found.parent].is_cut = true;
    }
    Some((elements, unread + level.len()))
}

/// The text field of the process `pid` that has the keyboard, if it is one in the window at `place` and
/// nothing about it must stay private.
fn field(pid: u32, place: Rect2D) -> Option<Field> {
    let focused = AxElement::application(pid).element("AXFocusedUIElement")?;
    let values = focused.values(&[
        "AXRole",
        "AXSubrole",
        "AXTitle",
        "AXDescription",
        "AXValue",
        "AXPosition",
        "AXSize",
        "AXEnabled",
        "AXWindow",
    ])?;
    let text = |index| values.string(index).unwrap_or_default();
    let (own_role, subrole) = (text(0), text(1));
    let takes_text = matches!(own_role.as_str(), "AXTextField" | "AXSearchField" | "AXTextArea" | "AXComboBox");
    if !takes_text || AxElement::is_password(&own_role, &subrole) || values.flag(7) == Some(false) {
        return None;
    }
    let (role, title, description) = (role(&own_role, &subrole), text(2), text(3));
    let labels = [title.as_str(), description.as_str()];
    if is_credential(&role, &labels, &text(4)) || is_embedded_terminal(&role, &labels) {
        return None;
    }
    is_near(values.element(8)?.place()?, place).then_some(())?;
    Some(Field {
        id: focused.id(),
        place: Some(values.place(5, 6)?),
        text: values.string(4),
        is_selected: false,
        can_be_set: false,
    })
}

struct Found {
    parent: usize,
    object: AxElement,
    /// The window it is in. A menu can reach out of it.
    within: Option<Rect2D>,
    /// Not so for the menu bar, whose open menus are looked at on their own.
    has_parts: bool,
}

/// The Accessibility API and the list of windows have no id in common, but both tell the place.
pub(crate) fn window_at(app: &AxElement, place: Rect2D) -> Option<AxElement> {
    let is_it = |window: &AxElement| window.place().is_some_and(|own| is_near(own, place));
    let focused = app.element("AXFocusedWindow").filter(is_it);
    focused.or_else(|| {
        // A sheet is a window of its own on the screen, but a part of another one here.
        let windows = app.elements("AXWindows").into_iter();
        windows.flat_map(|window| std::iter::once(window.clone()).chain(window.elements("AXSheets"))).find(is_it)
    })
}

fn is_near(a: Rect2D, b: Rect2D) -> bool {
    [a.x - b.x, a.y - b.y, a.width - b.width, a.height - b.height].iter().all(|distance| distance.abs() <= 2.0)
}

/// `None` if the application did not answer.
fn describe(object: &AxElement) -> Option<(Element, Vec<AxElement>)> {
    let values = object.values(&[
        "AXRole",
        "AXSubrole",
        "AXTitle",
        "AXDescription",
        "AXValue",
        "AXPosition",
        "AXSize",
        "AXEnabled",
        "AXFocused",
        "AXVisibleRows",
        "AXVisibleChildren",
        "AXChildren",
    ])?;
    let (own_role, subrole) = (values.string(0).unwrap_or_default(), values.string(1).unwrap_or_default());
    let place = values.place(5, 6);
    if AxElement::is_password(&own_role, &subrole) {
        let has_focus = values.flag(8) == Some(true);
        let element = Element { role: "password text".into(), place, has_focus, ..Element::default() };
        return Some((element, Vec::new()));
    }
    let role = role(&own_role, &subrole);
    let is_text = own_role == "AXStaticText";
    let texts = [values.string(2), values.string(3), values.string(4).filter(|_| is_text), by_place(&subrole)];
    let label = texts.into_iter().flatten().find(|text| !text.trim().is_empty()).unwrap_or_default();
    let value = match role.as_str() {
        "check box" | "radio button" | "toggle button" => if values.number(4) == Some(1.0) { "on" } else { "off" }.into(),
        "entry" | "text" | "combo box" | "spin button" | "push button menu" => values.string(4).unwrap_or_default(),
        _ => String::new(),
    };
    let children = [9, 10, 11].map(|index| values.elements(index)).into_iter().find(|list| !list.is_empty()).unwrap_or_default();
    // Static text repeats itself as a child in some toolkits.
    let children = if is_text { Vec::new() } else { children };
    Some((Element { role, label, value, place, is_disabled: values.flag(7) == Some(false), ..Element::default() }, children))
}

/// The buttons in a title bar have no label.
fn by_place(subrole: &str) -> Option<String> {
    let label = match subrole {
        "AXCloseButton" => "Close",
        "AXMinimizeButton" => "Minimize",
        "AXZoomButton" => "Zoom",
        "AXFullScreenButton" => "Full Screen",
        _ => return None,
    };
    Some(label.into())
}

/// The role that AT-SPI has for it, which the rest of Skyplane goes by. Others keep their name:
/// `AXColorWell` is `color well`.
fn role(role: &str, subrole: &str) -> String {
    let known = match (role, subrole) {
        (_, "AXToggle" | "AXSwitch") => "toggle button",
        (_, "AXTabButton") => "page tab",
        ("AXButton", _) => "push button",
        ("AXPopUpButton" | "AXMenuButton", _) => "push button menu",
        ("AXStaticText", _) => "label",
        ("AXTextField" | "AXSearchField", _) => "entry",
        ("AXTextArea", _) => "text",
        ("AXIncrementor", _) => "spin button",
        ("AXMenuBarItem", _) => "menu",
        ("AXOutline", _) => "tree",
        ("AXRow", _) => "table row",
        ("AXCell", _) => "table cell",
        ("AXWindow", _) => "frame",
        ("AXSheet", _) => "dialog",
        ("AXWebArea", _) => "document web",
        ("AXSplitGroup", _) => "split pane",
        ("AXScrollArea", _) => "scroll pane",
        ("AXGroup" | "AXLayoutArea" | "AXLayoutItem" | "AXSplitter" | "AXUnknown" | "", _) => "panel",
        _ => "",
    };
    if !known.is_empty() {
        return known.into();
    }
    let mut words = String::new();
    for c in role.trim_start_matches("AX").chars() {
        if c.is_uppercase() && !words.is_empty() {
            words.push(' ');
        }
        words.extend(c.to_lowercase());
    }
    words
}
