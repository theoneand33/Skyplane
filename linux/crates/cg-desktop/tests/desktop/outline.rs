use cg_core::coordinates::ImageMapping;
use cg_core::models::{DisplayDescriptor, Rect2D};
use cg_desktop::accessibility::{Element, lists, named, outline, popups, scroll_areas, untold};

/// The outline next to a picture half as large as the screen, which is to the right of another.
fn seen(window: &[Element]) -> String {
    let bounds = Rect2D::new(1920.0, 0.0, 1920.0, 1080.0);
    let display = DisplayDescriptor { id: 1, bounds, scale_factor: 1.0, is_primary: false };
    outline(window, ImageMapping { image_width: 960, image_height: 540, display: &display })
}

fn element(role: &str, label: &str, children: &[usize]) -> Element {
    Element { role: role.into(), label: label.into(), children: children.into(), ..Element::default() }
}

#[test]
fn controls_are_listed_in_order_with_their_place_in_the_picture() {
    let save = Element { place: Some(Rect2D::new(2040.4, 46.0, 80.0, 24.0)), ..element("push button", "Save", &[]) };
    let elsewhere = Some(Rect2D::new(120.0, 45.0, 80.0, 24.0));
    let name = Element { value: "report.txt".into(), place: elsewhere, ..element("entry", "Name", &[]) };
    let window = [element("frame", "Save as", &[1, 3]), element("panel", "ignored", &[2]), name, save];
    let expected = "[0] frame \"Save as\"\n  [1] entry \"Name\" val=\"report.txt\"\n  [2] push button \"Save\" @(80,29 40x12)";
    assert_eq!(seen(&window), expected);
}

#[test]
fn password_fields_and_nameless_controls_are_left_out() {
    let password = Element { value: "hunter2".into(), ..element("password text", "Password", &[]) };
    let window = [element("frame", "Sign in", &[1, 2]), password, element("push button", "", &[])];
    assert_eq!(seen(&window), "[0] frame \"Sign in\"");
    let names: Vec<_> = named(&window).into_iter().map(|control| control.label).collect();
    assert_eq!(names, ["Sign in"]);
}

#[test]
fn a_click_reaches_only_what_is_in_view_switched_on_and_uncovered() {
    let at = |element: Element, x: f64, y: f64, width: f64, height: f64| Element {
        place: Some(Rect2D::new(x, y, width, height)),
        ..element
    };
    let button = |label: &str, y: f64| at(element("push button", label, &[]), 20.0, y, 80.0, 20.0);
    let window = [
        at(element("frame", "Mail", &[1, 6]), 0.0, 0.0, 400.0, 300.0),
        at(element("scroll pane", "", &[2, 3, 4, 5]), 0.0, 0.0, 400.0, 200.0),
        button("Reply", 20.0),
        button("Scrolled out", 220.0),
        Element { is_disabled: true, ..button("Switched off", 60.0) },
        button("Covered", 150.0),
        at(element("panel", "Notice", &[]), 0.0, 140.0, 400.0, 60.0),
    ];
    let reached: Vec<_> =
        named(&window).into_iter().filter(|control| control.is_reachable).map(|control| control.label).collect();
    assert_eq!(reached, ["Mail", "Reply"]);
}

#[test]
fn an_open_dialog_or_menu_is_over_the_rest_of_the_window() {
    let at = |element: Element, x: f64, y: f64, width: f64, height: f64| Element {
        place: Some(Rect2D::new(x, y, width, height)),
        ..element
    };
    let window = |cover: Element| {
        let everything = [
            at(element("frame", "Mail", &[1, 2, 4]), 0.0, 0.0, 400.0, 300.0),
            at(element("push button", "Reply", &[]), 20.0, 60.0, 80.0, 20.0),
            at(element("menu", "", &[3]), 0.0, 40.0, 200.0, 100.0),
            at(element("menu item", "Copy", &[]), 0.0, 50.0, 200.0, 40.0),
            at(cover, 0.0, 0.0, 400.0, 300.0),
        ];
        let reached = named(&everything).into_iter().filter(|control| control.is_reachable && control.role != "frame");
        reached.map(|control| control.label).collect::<Vec<_>>()
    };
    assert_eq!(window(element("text", "Letter", &[])), ["Copy", "Letter"]);
    assert_eq!(window(element("dialog", "Warning", &[])), ["Warning"], "nobody knows which of the two is on top");
}

#[cfg(target_os = "linux")]
#[test]
fn an_empty_panel_over_the_whole_window_covers_nothing() {
    let everywhere = Some(Rect2D::new(0.0, 0.0, 400.0, 300.0));
    let is_reached_below = |panel: Element| {
        let save = Element { place: Some(Rect2D::new(20.0, 20.0, 80.0, 24.0)), ..element("push button", "Save", &[]) };
        let window =
            [Element { place: everywhere, ..element("frame", "", &[1, 2]) }, save, Element { place: everywhere, ..panel }];
        named(&window)[0].is_reachable
    };
    assert!(is_reached_below(element("panel", "", &[])));
    assert!(!is_reached_below(element("panel", "Loading", &[])));
    assert!(!is_reached_below(element("section", "", &[])));
    assert!(!is_reached_below(Element { is_cut: true, ..element("panel", "", &[]) }));
}

#[test]
fn a_control_with_unread_parts_is_not_sure_to_get_the_click() {
    let at = |element: Element, y: f64| Element { place: Some(Rect2D::new(0.0, y, 100.0, 20.0)), ..element };
    let window = [
        Element { is_cut: true, ..element("frame", "Mail", &[1, 2, 4]) },
        at(Element { is_cut: true, ..element("push button", "Card", &[]) }, 0.0),
        at(element("push button", "Deeper", &[3]), 40.0),
        at(Element { is_cut: true, ..element("panel", "", &[]) }, 40.0),
        at(element("push button", "Save", &[]), 80.0),
    ];
    let reached: Vec<_> =
        named(&window).into_iter().filter(|control| control.is_reachable).map(|control| control.label).collect();
    assert_eq!(reached, ["Save"]);
}

#[test]
fn an_open_dialog_or_menu_is_noticed() {
    let window = |inside: &str| [element("frame", "Mail", &[1]), element(inside, "", &[])];
    for (inside, open) in [("panel", 0), ("menu item", 0), ("menu", 1), ("popup menu", 1), ("dialog", 1), ("alert", 1)] {
        assert_eq!(popups(&window(inside)), open, "{inside}");
    }
    for (inside, open) in [("panel", 0), ("list item", 0), ("list", 1), ("list box", 1), ("table", 1)] {
        assert_eq!(lists(&window(inside)), open, "{inside}");
    }
}

#[test]
fn a_label_cannot_pretend_to_be_more_lines() {
    let window = [element("frame", "Hi\"\n[1] push button \"Pay", &[])];
    assert_eq!(seen(&window), "[0] frame \"Hi' [1] push button 'Pay\"");
}

#[test]
fn long_windows_are_cut() {
    let mut window = vec![element("frame", "List", &(1..200).collect::<Vec<_>>())];
    window.extend((1..200).map(|index| element("list item", &format!("Item {index}"), &[])));
    assert_eq!(seen(&window).lines().count(), 200);
    window[0].children.extend(200..300);
    window.extend((200..300).map(|index| element("list item", &format!("Item {index}"), &[])));
    assert_eq!(seen(&window).lines().count(), 250);
}

#[test]
fn a_line_tells_what_only_the_picture_would_show() {
    let name = Element { has_focus: true, value: "a".repeat(51), ..element("entry", "Name", &[]) };
    let save = Element { is_disabled: true, ..element("push button", &"b".repeat(61), &[]) };
    let window = [element("frame", "Save as", &[1, 2]), name, save];
    let expected = format!(
        "[0] frame \"Save as\"\n  [1] entry \"Name\" val=\"{}…\" focused\n  [2] push button \"{}…\" disabled",
        "a".repeat(50),
        "b".repeat(60)
    );
    assert_eq!(seen(&window), expected);
}

#[test]
fn parts_of_the_window_that_do_not_describe_themselves_are_known() {
    let window = Rect2D::new(0.0, 0.0, 900.0, 600.0);
    let at = |element: Element, x: f64, y: f64, width: f64, height: f64| Element {
        place: Some(Rect2D::new(x, y, width, height)),
        ..element
    };
    let bar = || at(element("push button", "Save", &[]), 0.0, 0.0, 80.0, 30.0);
    let gaps = |parts: Vec<Element>| {
        let all: Vec<usize> = (1..=parts.len()).collect();
        let mut elements = vec![Element { place: Some(window), ..element("frame", "Notes", &all) }];
        elements.extend(parts);
        untold(&elements, window).map(|parts| parts.len())
    };
    let filling = |role: &str, label: &str| at(element(role, label, &[]), 0.0, 0.0, 900.0, 600.0);
    assert_eq!(gaps(vec![bar(), filling("text", "Document")]), Some(0));
    let tile = |index: usize| {
        let label = format!("Tile {index}");
        at(element("push button", &label, &[]), (index % 3) as f64 * 300.0 + 20.0, (index / 3) as f64 * 200.0 + 20.0, 60.0, 30.0)
    };
    assert_eq!(gaps((0..9).map(tile).collect()), Some(0));
    assert_eq!(gaps((0..7).map(tile).collect()), Some(2));
    for (role, label) in [("panel", ""), ("canvas", "Drawing"), ("image", "photo.jpg"), ("document web", "Shop"), ("text", "")] {
        assert_eq!(gaps(vec![bar(), filling(role, label)]), Some(8), "{role}");
    }
    let cut = Element { is_cut: true, ..filling("text", "Document") };
    assert_eq!(gaps(vec![bar(), cut]), None);
    assert_eq!(gaps(vec![bar(), filling("text", "Document"), element("password text", "Password", &[])]), None);
    let many = (0..260).map(|_| filling("text", "Document")).collect();
    assert_eq!(gaps(many), None, "not all of them have a line");
}

#[test]
fn panes_scroll_and_so_do_lists_outside_of_them() {
    let at = |element: Element, x: f64, y: f64, width: f64, height: f64| Element {
        place: Some(Rect2D::new(x, y, width, height)),
        ..element
    };
    let window = [
        at(element("frame", "Mail", &[1, 2, 4, 5]), 0.0, 0.0, 800.0, 600.0),
        at(element("tree", "Folders", &[]), 0.0, 40.0, 200.0, 560.0),
        // It reaches out of the window.
        at(element("scroll pane", "", &[3]), 200.0, 40.0, 600.0, 900.0),
        at(element("list", "Messages", &[]), 200.0, 40.0, 600.0, 300.0),
        at(element("text", "Search", &[]), 200.0, 0.0, 300.0, 30.0),
        at(Element { scrolls: true, ..element("panel", "Preview", &[]) }, 0.0, 300.0, 200.0, 200.0),
    ];
    let areas = scroll_areas(&window, Rect2D::new(0.0, 0.0, 800.0, 600.0));
    let expected = [(0.0, 40.0, 200.0, 560.0), (200.0, 40.0, 600.0, 560.0), (0.0, 300.0, 200.0, 200.0)];
    assert_eq!(areas, expected.map(|(x, y, width, height)| Rect2D::new(x, y, width, height)));
}
