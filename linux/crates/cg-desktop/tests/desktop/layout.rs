use cg_core::models::Rect2D;
use cg_desktop::accessibility::{Element, Layout};

fn element(role: &str, (x, y, width, height): (f64, f64, f64, f64), children: &[usize]) -> Element {
    Element { role: role.into(), place: Some(Rect2D::new(x, y, width, height)), children: children.into(), ..Element::default() }
}

/// Where the elements are on the screen, for a window at (100, 50).
fn places(mut elements: Vec<Element>, width: f64, height: f64) -> Vec<(f64, f64, f64, f64)> {
    Layout::of(&elements, Rect2D::new(100.0, 50.0, width, height)).apply(&mut elements);
    let place = |element: Element| element.place.map(|place| (place.x, place.y, place.width, place.height)).unwrap();
    elements.into_iter().map(place).collect()
}

#[test]
fn a_window_without_a_shadow_begins_at_its_corner() {
    let window = vec![element("frame", (0.0, 0.0, 800.0, 600.0), &[1]), element("push button", (20.0, 30.0, 80.0, 24.0), &[])];
    assert_eq!(places(window, 800.0, 600.0)[1], (120.0, 80.0, 80.0, 24.0));
}

#[test]
fn the_shadow_around_a_window_is_no_part_of_it() {
    // The shadow of a floating window is not the same on all sides. These are Chromium's.
    let window = vec![
        element("frame", (0.0, 0.0, 1632.0, 1042.0), &[1]),
        element("panel", (16.0, 10.0, 1600.0, 1000.0), &[2]),
        element("push button", (36.0, 40.0, 80.0, 24.0), &[]),
    ];
    assert_eq!(places(window, 1600.0, 1000.0)[2], (120.0, 80.0, 80.0, 24.0));
}

/// What Chromium tells on a screen with 1.25 pixels for each point.
fn browser(inside: Vec<Element>) -> Vec<Element> {
    let mut window = vec![
        element("frame", (0.0, 0.0, 1300.0, 820.0), &[1]),
        element("panel", (10.0, 10.0, 1280.0, 800.0), &[2, 3]),
        element("push button", (30.0, 40.0, 80.0, 24.0), &[]),
        element("panel", (10.0, 97.0, 1280.0, 713.0), &[4]),
        element("document web", (12.0, 121.0, 1600.0, 892.0), &[5]),
    ];
    window.extend(inside);
    window
}

#[test]
fn a_page_that_counts_in_pixels_is_put_where_it_is() {
    let places = places(browser(vec![element("check box", (137.5, 246.25, 100.0, 25.0), &[])]), 1280.0, 800.0);
    assert_eq!(places[2], (120.0, 80.0, 80.0, 24.0), "around the page");
    assert_eq!(places[5], (200.0, 237.0, 80.0, 20.0), "on the page");
}

#[test]
fn a_page_within_a_page_counts_like_it() {
    let inner = [
        element("internal frame", (12.0, 121.0, 800.0, 446.0), &[6]),
        element("document web", (12.0, 121.0, 1000.0, 557.5), &[7]),
        element("check box", (137.5, 246.25, 100.0, 25.0), &[]),
    ];
    assert_eq!(places(browser(inner.into()), 1280.0, 800.0)[7], (200.0, 237.0, 80.0, 20.0));
}

#[test]
fn a_page_that_does_not_fill_what_is_around_it_keeps_its_unit() {
    let window = vec![
        element("frame", (0.0, 0.0, 800.0, 600.0), &[1]),
        element("document web", (0.0, 0.0, 400.0, 300.0), &[2]),
        element("check box", (40.0, 40.0, 20.0, 20.0), &[]),
    ];
    assert_eq!(places(window, 800.0, 600.0)[2], (140.0, 90.0, 20.0, 20.0));
}
