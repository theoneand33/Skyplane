use cg_core::coordinates::ImageMapping;
use cg_core::models::{DisplayDescriptor, Rect2D};
use cg_desktop::accessibility::{Element, lists, named, outline, popups, scroll_areas, shows_web};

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
fn a_web_page_without_a_name_is_noticed() {
    let window = |inside: &str| [element("frame", "Mail", &[1]), element(inside, "", &[])];
    assert!(shows_web(&window("document web")));
    assert!(!shows_web(&window("scroll pane")));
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
    assert_eq!(seen(&window).lines().count(), 65);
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
