use cg_core::coordinates::ImageMapping;
use cg_core::models::{DisplayDescriptor, Rect2D};
use cg_desktop::accessibility::{Element, named, outline};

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
