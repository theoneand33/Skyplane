//! What Cloudglide draws on the screen, with made-up answers. For one picture:
//! `cargo run -p cg-ui --example ink -- --scene marks --snap marks.png --at 2`

use cg_core::coordinates::ImageMapping;
use cg_core::models::{AnnotationKind as Kind, DisplayDescriptor, Point2D, Rect2D, ScreenAnnotation};
use cg_ui::ink::{self, Ink};
use cg_ui::placement::Rect;
use rune::{AppSpec, Color, Cx, El, el};

const SIZE: (f32, f32) = (900.0, 560.0);

fn new() -> Ink {
    let mut ink = Ink::new(SIZE);
    ink.keep_clear(SIZE, Some(Rect { x: 330.0, y: 498.0, w: 240.0, h: 40.0 }));
    ink
}

fn draw(ink: &mut Ink, items: &[ScreenAnnotation]) {
    let bounds = Rect2D::new(0.0, 0.0, 900.0, 560.0);
    let display = DisplayDescriptor { id: 0, bounds, scale_factor: 1.0, is_primary: true };
    ink.draw(items, &ImageMapping { image_width: 900, image_height: 560, display: &display }, 0.0);
}

fn mark(kind: Kind, label: &str, [x, y, w, h]: [f64; 4]) -> ScreenAnnotation {
    ScreenAnnotation { rect: Some(Rect2D::new(x, y, w, h)), label: Some(label.into()), ..ScreenAnnotation::new(kind) }
}

fn arrow(from: [f64; 2], to: [f64; 2]) -> ScreenAnnotation {
    ScreenAnnotation {
        point: Some(Point2D::new(from[0], from[1])),
        to_point: Some(Point2D::new(to[0], to[1])),
        color_hex: "#6FB7FF".into(),
        ..ScreenAnnotation::new(Kind::Arrow)
    }
}

/// The overlay on something like a window, with boxes where the scenes point.
fn view(ink: &Ink, cx: &mut Cx<Ink>) -> El {
    let gray = |light: f32| Color { r: light, g: light, b: light, a: 1.0 };
    let block = |x, y, w, h| el().absolute(x, y).size(w, h).radius(5.0).fill(gray(0.75));
    let blocks = [block(90.0, 90.0, 110.0, 32.0), block(230.0, 90.0, 110.0, 32.0), block(90.0, 190.0, 420.0, 14.0)];
    let more = [block(620.0, 250.0, 180.0, 120.0), block(330.0, 498.0, 240.0, 40.0)];
    let desktop = el().absolute(0.0, 0.0).w_full().h_full().fill(gray(0.93)).children(blocks).children(more);
    el().w_full().h_full().child(desktop).child(ink::view(ink, cx))
}

fn main() {
    rune::run(AppSpec::<Ink> {
        poll: Some(Ink::poll),
        scenes: &[
            ("marks", |ink| {
                let marks = [
                    mark(Kind::HighlightBox, "Save", [90.0, 90.0, 110.0, 32.0]),
                    mark(Kind::TargetRing, "Print", [230.0, 90.0, 110.0, 32.0]),
                    mark(Kind::Underline, "The sentence in question", [90.0, 190.0, 420.0, 14.0]),
                    arrow([540.0, 420.0], [620.0, 330.0]),
                ];
                draw(ink, &marks);
            }),
            ("answer", |ink| {
                draw(ink, &[mark(Kind::HighlightBox, "Chart", [620.0, 250.0, 180.0, 120.0])]);
                let text = "Sales grew by a third between March and June, mostly because of the new shop in Wellington.";
                ink.say(text, 0.0);
            }),
            ("pointer", |ink| ink.point([145.0, 106.0], "Saving the document", 0.0)),
            ("click", |ink| {
                ink.point([145.0, 106.0], "Saving the document", 0.0);
                ink.click(0.1);
            }),
            ("reply", |ink| ink.say("Done.", 0.0)),
            ("long", |ink| ink.say(&"This answer is much longer than anyone would like to read here. ".repeat(40), 0.0)),
        ],
        ..AppSpec::new("Cloudglide", SIZE, new, view)
    });
}
