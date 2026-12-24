use crate::support::*;
use cg_core::controls::Controls;
use cg_core::engine::TurnEnd;
use cg_core::models::*;
use cg_core::movement::Shades;
use std::sync::{Arc, Mutex};

use DesktopActionKind as Kind;

/// The picture is a quarter as wide and high as the screen, 1440 by 900 points.
const WIDTH: usize = 360;
const HEIGHT: usize = 225;
const LINE: usize = 10;

/// A document of `lines` numbered lines that fills the window, scrolled to `at`, in pixels of the picture.
fn document(lines: usize, at: usize) -> ScreenFrame {
    let shades = Shades::new(WIDTH, HEIGHT, |x, y| {
        let (line, word) = ((y + at) / LINE, x / 40);
        let mixed = (line * 7_919 + word * 104_729).wrapping_mul(2_654_435_761) >> 7;
        if line < lines && (y + at) % LINE < 6 && !mixed.is_multiple_of(4) { (mixed % 170) as u8 } else { 255 }
    });
    let shown = (at.div_ceil(LINE)..(at + HEIGHT) / LINE).filter(|line| *line < lines);
    let named = shown.map(|line| control("label", &format!("Line {line}"), 0.0, ((line * LINE - at) * 4) as f64)).collect();
    let controls = Controls { window: display().bounds, named, unread: 0, page: None, scroll_areas: vec![display().bounds] };
    ScreenFrame {
        image_width: WIDTH as u32,
        image_height: HEIGHT as u32,
        controls: Some(Arc::new(controls)),
        shades: Some(Arc::new(shades)),
        ..frame(1)
    }
}

/// A window that shows the document and scrolls it, by `gain` times what it is asked.
fn reading(model: Model, lines: usize, gain: f64) -> Setup {
    let at = Mutex::new(0.0_f64);
    let last = (lines * LINE - HEIGHT) as f64;
    world(model).showing(document(lines, 0)).on_action(move |action, screen| {
        if action.kind == Kind::Scroll {
            let mut at = at.lock().unwrap();
            *at = (*at - action.delta_y.unwrap_or(0.0) * gain).clamp(0.0, last).round();
            let ScreenFrame { controls, shades, .. } = document(lines, *at as usize);
            (screen.controls, screen.shades) = (controls, shades);
        }
    })
}

fn silent() -> Model {
    Model::answering(|_| panic!("the model is not needed"))
}

fn scroll_to(text: &str) -> DesktopAction {
    DesktopAction { text: Some(text.into()), delta_y: Some(-1.0), kind: Kind::ScrollTo, ..scroll_at(180.0, 100.0) }
}

fn scroll_at(x: f64, y: f64) -> DesktopAction {
    DesktopAction { x: Some(x), y: Some(y), delta_y: Some(-60.0), ..DesktopAction::new(Kind::Scroll) }
}

/// The distances that the desktop was told to scroll.
fn scrolled(world: &World) -> Vec<f64> {
    let executed = world.desktop.executed.lock().unwrap();
    executed.iter().filter_map(|(action, _)| action.delta_y.map(f64::round)).collect()
}

fn sees(world: &World, label: &str) -> bool {
    let mut found = false;
    world.screen.change(|now| found = now.controls.as_ref().unwrap().named.iter().any(|control| control.label == label));
    found
}

#[tokio::test]
async fn the_amount_is_a_part_of_what_scrolls() {
    for (said, delta_y) in
        [("scroll down a tiny bit", -11.0), ("scroll down a bit", -34.0), ("scroll down", -113.0), ("scroll down a page", -191.0)]
    {
        let (world, result) = reading(silent(), 200, 1.0).run(said).await;
        assert_eq!((result.end, scrolled(&world)), (TurnEnd::Succeeded, vec![delta_y]), "{said}");
    }
}

#[tokio::test]
async fn the_largest_part_scrolls_if_nothing_tells_which_one_is_meant() {
    let mut screen = document(200, 0);
    let mut controls = Controls::clone(screen.controls.as_ref().unwrap());
    controls.scroll_areas = vec![Rect2D::new(0.0, 0.0, 240.0, 900.0), Rect2D::new(240.0, 0.0, 1200.0, 400.0)];
    screen.controls = Some(Arc::new(controls));
    let (world, _) = world(silent()).showing(screen).run("scroll down").await;
    let scroll = world.desktop.executed.lock().unwrap()[0].0.clone();
    assert_eq!((scroll.x, scroll.y, scroll.delta_y), (Some(210.0), Some(50.0), Some(-50.0)));
}

#[tokio::test]
async fn at_the_end_the_user_hears_that_nothing_moved() {
    let (_, result) = reading(silent(), 200, 1.0).run("scroll up").await;
    assert_eq!((result.end, result.reply.as_str()), (TurnEnd::Failed, "Nothing moved. This may be the end of it."));
}

#[tokio::test]
async fn more_and_too_far_go_on_from_the_last_scroll() {
    let world = reading(silent(), 200, 1.0).start();
    for said in ["scroll down a page", "a bit more", "too far", "more"] {
        assert_eq!(world.engine.submit(said, None).await.end, TurnEnd::Succeeded, "{said}");
    }
    assert_eq!(scrolled(&world), [-191.0, -34.0, 34.0, 34.0]);
}

#[tokio::test]
async fn more_of_something_else_is_for_the_model() {
    let (world, _) = reading(Model::script(vec![say("More of what?", done(vec![]))]), 200, 1.0).run("more").await;
    assert_eq!((world.model.calls(), scrolled(&world).len()), (1, 0));
}

#[tokio::test]
async fn to_the_bottom_goes_on_until_nothing_moves() {
    let (world, result) = reading(silent(), 400, 1.0).run("scroll to the bottom").await;
    assert_eq!(result.end, TurnEnd::Succeeded);
    assert!(sees(&world, "Line 399"));
}

#[tokio::test]
async fn the_model_may_go_on_for_as_long_as_the_view_moves_and_hears_how_far() {
    let model = Model::script(vec![check(vec![scroll_at(180.0, 100.0)]); 6]);
    let (world, _) = reading(model, 200, 1.0).max_steps(6).run("Read all of it").await;
    assert_eq!(world.desktop.count(Kind::Scroll), 6);
    let contexts = world.model.contexts.lock().unwrap();
    assert_eq!(contexts[1].previous_outcomes[0].detail, "The view moved down by 60 px of the screenshot");
}

#[tokio::test]
async fn a_search_stops_where_the_text_is_even_if_the_window_scrolls_too_far() {
    for gain in [1.0, 1.8] {
        let model = Model::script(vec![check(vec![scroll_to("line 150")]), done(vec![])]);
        let (world, result) = reading(model, 400, gain).run("Find line 150").await;
        assert_eq!((result.end, world.model.calls()), (TurnEnd::Succeeded, 2));
        assert!(sees(&world, "Line 150"), "{gain}: {:?}", result.outcomes);
    }
}

#[tokio::test]
async fn a_search_without_result_is_told_to_the_model() {
    let model = Model::script(vec![check(vec![scroll_to("Appendix")]), done(vec![])]);
    let (world, _) = reading(model, 100, 1.0).run("Find the appendix").await;
    let contexts = world.model.contexts.lock().unwrap();
    assert_eq!(contexts[1].previous_outcomes[0].detail, "Reached the end without seeing “Appendix”");
}
