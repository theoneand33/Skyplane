use cg_core::coordinates::ImageMapping;
use cg_core::models::{AnnotationKind, DisplayDescriptor, Point2D, Rect2D, ScreenAnnotation};
use cg_ui::ink::{self, Ink};
use cg_ui::placement::Rect;
use rune::{Env, Runtime};

const SCREEN: (f32, f32) = (1200.0, 800.0);
const BAR: Rect = Rect { x: 480.0, y: 700.0, w: 240.0, h: 40.0 };
/// Longer than any line takes to draw.
const DRAWN: f64 = 1.5;

struct Overlay {
    runtime: Runtime<Ink>,
    now: f64,
}

impl Overlay {
    fn new() -> Self {
        let mut ink = Ink::new(SCREEN);
        ink.keep_clear((SCREEN.0, SCREEN.1 - 40.0), Some(BAR));
        Self { runtime: Runtime::new(ink, ink::view, SCREEN, Env { system_dark: true, scale: 1.0 }), now: 0.0 }
    }

    fn change(&mut self, change: impl FnOnce(&mut Ink, f64)) {
        let now = self.now;
        self.runtime.update(|ink, _| change(ink, now));
        self.wait(0.0);
    }

    fn wait(&mut self, seconds: f64) {
        self.now += seconds;
        let now = self.now;
        self.runtime.update(|ink, tx| {
            ink.poll(now, tx);
        });
        // Rune fades removed elements out by itself.
        self.runtime.frame(1.0 / 60.0);
        self.runtime.settle_all();
        self.runtime.frame(1.0 / 60.0);
    }

    /// The model saw a picture at twice the size of the screen.
    fn draw(&mut self, items: &[ScreenAnnotation]) {
        let bounds = Rect2D::new(1920.0, 0.0, 1200.0, 800.0);
        let display = DisplayDescriptor { id: 1, bounds, scale_factor: 2.0, is_primary: false };
        self.change(|ink, now| ink.draw(items, &ImageMapping { image_width: 2400, image_height: 1600, display: &display }, now));
    }

    fn is_empty(&self) -> bool {
        self.runtime.state.is_empty()
    }

    fn shows(&self, key: &str) -> bool {
        self.runtime.presented(key).is_some()
    }

    fn card(&self, text: &str) -> Rect {
        let [x, y, w, h] = self.runtime.presented(text).unwrap_or_else(|| panic!("no card {text:?}")).0;
        Rect { x, y, w, h }
    }
}

/// A mark around a place, given in points of the screen.
fn mark(id: &str, label: &str, at: [f64; 4]) -> ScreenAnnotation {
    let [x, y, w, h] = at.map(|value| value * 2.0);
    ScreenAnnotation {
        id: id.into(),
        rect: Some(Rect2D::new(x, y, w, h)),
        label: (!label.is_empty()).then(|| label.into()),
        ..ScreenAnnotation::new(AnnotationKind::HighlightBox)
    }
}

fn is_inside(card: Rect) -> bool {
    card.x >= 0.0 && card.y >= 0.0 && card.right() <= SCREEN.0 && card.bottom() <= SCREEN.1 - 40.0
}

#[test]
fn a_drawing_stays_long_enough_to_read_and_then_goes() {
    let mut overlay = Overlay::new();
    assert!(overlay.is_empty());
    overlay.draw(&[mark("a", "Save", [100.0, 100.0, 80.0, 30.0])]);
    overlay.wait(6.0);
    assert!(overlay.shows("line-0"));
    overlay.wait(9.0);
    assert!(overlay.is_empty() && !overlay.shows("line-0"));
}

#[test]
fn several_marks_have_names_but_a_single_one_needs_none() {
    let mut overlay = Overlay::new();
    overlay.draw(&[mark("a", "Save", [100.0, 100.0, 80.0, 30.0])]);
    overlay.wait(DRAWN);
    assert!(!overlay.shows("Save"));
    overlay.draw(&[mark("b", "Open", [100.0, 100.0, 80.0, 30.0]), mark("c", "Print", [100.0, 160.0, 80.0, 30.0])]);
    overlay.wait(DRAWN);
    let (open, print) = (overlay.card("Open"), overlay.card("Print"));
    assert_eq!(open.overlap(&print), 0.0);
    let targets = [Rect { x: 100.0, y: 100.0, w: 80.0, h: 30.0 }, Rect { x: 100.0, y: 160.0, w: 80.0, h: 30.0 }];
    for card in [open, print] {
        assert!(is_inside(card) && targets.iter().all(|target| card.overlap(target) == 0.0), "{card:?}");
    }
}

#[test]
fn added_marks_are_drawn_after_the_ones_that_are_there() {
    let mut overlay = Overlay::new();
    let first = mark("a", "", [100.0, 100.0, 80.0, 30.0]);
    overlay.draw(std::slice::from_ref(&first));
    overlay.draw(&[first, mark("b", "", [300.0, 100.0, 80.0, 30.0])]);
    assert!(overlay.shows("line-0") && !overlay.shows("line-1"), "the pen is still at the first mark");
    overlay.wait(DRAWN);
    assert!(overlay.shows("line-1"));
    overlay.draw(&[mark("c", "", [500.0, 100.0, 80.0, 30.0])]);
    overlay.wait(DRAWN);
    assert!(overlay.shows("line-0") && !overlay.shows("line-1"), "other marks replace them");
}

#[test]
fn an_answer_is_next_to_what_it_is_about_and_never_on_the_bar() {
    let mut overlay = Overlay::new();
    overlay.change(|ink, now| ink.say("It is half past two.", now));
    let above_bar = overlay.card("It is half past two.");
    assert!(above_bar.bottom() <= BAR.y && is_inside(above_bar), "{above_bar:?}");
    overlay.change(|ink, _| ink.clear());

    let target = Rect { x: 500.0, y: 640.0, w: 200.0, h: 40.0 };
    overlay.draw(&[mark("a", "", [500.0, 640.0, 200.0, 40.0])]);
    let text = "This is the button that sends the message to everyone in the conversation.";
    overlay.change(|ink, now| ink.say(text, now));
    let answer = overlay.card(text);
    assert!(is_inside(answer) && answer.overlap(&target) == 0.0 && answer.overlap(&BAR) == 0.0, "{answer:?}");
    assert!(answer.grown(60.0).overlap(&target) > 0.0, "{answer:?} is far from the mark");
    overlay.wait(20.0);
    assert!(overlay.is_empty());
}

#[test]
fn a_long_answer_stays_until_it_can_be_read() {
    let mut overlay = Overlay::new();
    // Some 500 letters, which take half a minute.
    let text = "The invoice is in the folder of last month. ".repeat(12);
    overlay.change(|ink, now| ink.say(&text, now));
    overlay.wait(30.0);
    assert!(!overlay.is_empty());
    overlay.wait(35.0);
    assert!(overlay.is_empty());
}

#[test]
fn cards_are_larger_for_a_user_who_reads_larger_text() {
    let mut overlay = Overlay::new();
    overlay.change(|ink, now| ink.say("It is half past two.", now));
    let usual = overlay.card("It is half past two.");
    overlay.change(|ink, now| {
        ink.enlarge(1.5);
        ink.say("It is half past two.", now);
    });
    let large = overlay.card("It is half past two.");
    assert!(large.h > usual.h * 1.3 && large.w > usual.w * 1.3 && is_inside(large), "{usual:?} {large:?}");
}

#[test]
fn the_pointer_says_what_it_does_for_a_moment() {
    let mut overlay = Overlay::new();
    overlay.change(|ink, now| ink.point([1190.0, 10.0], " Closing the window ", now));
    let card = overlay.card("Closing the window");
    assert!(is_inside(card), "{card:?}");
    overlay.wait(1.5);
    overlay.change(|ink, now| ink.click(now));
    overlay.wait(1.5);
    assert!(overlay.shows("pointer"), "a click keeps it a little longer");
    overlay.wait(0.5);
    assert!(overlay.is_empty());
}

#[test]
fn its_window_is_there_only_while_there_is_something_to_see() {
    let mut overlay = Overlay::new();
    let (sender, shown) = std::sync::mpsc::channel();
    overlay.runtime.state.attach(move |visible| sender.send(visible).unwrap());
    overlay.wait(1.0);
    overlay.change(|ink, now| ink.say("Done.", now));
    overlay.wait(1.0);
    assert_eq!(shown.try_iter().collect::<Vec<_>>(), [true]);
    overlay.runtime.state.restore();
    assert_eq!(shown.try_iter().collect::<Vec<_>>(), [true]);
    overlay.wait(5.0);
    assert_eq!(shown.try_iter().collect::<Vec<_>>(), [false]);
    overlay.change(|ink, now| ink.say("Done.", now));
    overlay.change(|ink, _| ink.clear());
    assert_eq!(shown.try_iter().collect::<Vec<_>>(), [true, false]);
}

#[test]
fn marks_without_a_place_are_left_out() {
    let mut overlay = Overlay::new();
    let nowhere = ScreenAnnotation::new(AnnotationKind::Arrow);
    let mut broken = mark("a", "Broken", [f64::NAN, 0.0, 10.0, 10.0]);
    broken.point = Some(Point2D::new(f64::INFINITY, 0.0));
    overlay.draw(&[nowhere, broken]);
    assert!(overlay.is_empty());
    let mut off_screen = mark("b", "Far away", [5000.0, 5000.0, 10.0, 10.0]);
    off_screen.kind = AnnotationKind::TargetRing;
    overlay.draw(&[off_screen, mark("c", "Here", [10.0, 10.0, 20.0, 20.0])]);
    overlay.wait(DRAWN);
    assert!(is_inside(overlay.card("Far away")));
}
