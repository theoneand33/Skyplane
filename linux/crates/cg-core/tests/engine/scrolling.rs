use crate::support::*;
use cg_core::controls::{Control, Controls};
use cg_core::engine::TurnEnd;
use cg_core::models::*;
use cg_core::movement::Shades;
use std::sync::{Arc, Mutex};

use DesktopActionKind as Kind;

/// The picture is a quarter as wide and high as the screen, 1440 by 900 points.
const WIDTH: usize = 360;
const HEIGHT: usize = 225;
const LINE: usize = 10;

/// The last part of the SplitMix64 generator. A simpler one makes lines that nearly repeat.
fn mix(value: u64) -> u64 {
    let value = value.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    let value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    value ^ (value >> 31)
}

/// A document of `lines` numbered lines that fills the window, scrolled to `at`, in pixels of the picture. Lines 20, 60,
/// 100 and so on say "Reply" instead.
fn document(lines: usize, at: usize) -> ScreenFrame {
    let shades = Shades::new(WIDTH, HEIGHT, |x, y| {
        let (line, word) = ((y + at) / LINE, x / 40);
        let mixed = mix((word as u64) << 32 | line as u64);
        if line < lines && (y + at) % LINE < 6 && !mixed.is_multiple_of(4) { (mixed % 170) as u8 } else { 255 }
    });
    let shown = (at.div_ceil(LINE)..(at + HEIGHT) / LINE).filter(|line| *line < lines);
    let says = |line: usize| if line % 40 == 20 { "Reply".to_owned() } else { format!("Line {line}") };
    let labels = shown.map(|line| control("label", &says(line), 0.0, ((line * LINE - at) * 4) as f64));
    let title = Control { place: Some(display().bounds), ..control("frame", "All about line 150", 0.0, 0.0) };
    let named = [title].into_iter().chain(labels).collect();
    let controls = Controls {
        window: display().bounds,
        named,
        unread: 0,
        page: None,
        scroll_areas: vec![display().bounds],
        shows_web: false,
    };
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

#[tokio::test(start_paused = true)]
async fn the_amount_is_a_part_of_what_scrolls() {
    for (said, delta_y) in
        [("scroll down a tiny bit", -11.0), ("scroll down a bit", -34.0), ("scroll down", -113.0), ("scroll down a page", -191.0)]
    {
        let (world, result) = reading(silent(), 200, 1.0).run(said).await;
        assert_eq!((result.end, scrolled(&world)), (TurnEnd::Succeeded, vec![delta_y]), "{said}");
    }
}

#[tokio::test(start_paused = true)]
async fn the_largest_part_scrolls_if_nothing_tells_which_one_is_meant() {
    let mut screen = document(200, 0);
    let mut controls = Controls::clone(screen.controls.as_ref().unwrap());
    controls.scroll_areas = vec![Rect2D::new(0.0, 0.0, 240.0, 900.0), Rect2D::new(240.0, 0.0, 1200.0, 400.0)];
    screen.controls = Some(Arc::new(controls));
    let (world, _) = world(silent()).showing(screen).run("scroll down").await;
    let scroll = world.desktop.executed.lock().unwrap()[0].0.clone();
    assert_eq!((scroll.x, scroll.y, scroll.delta_y), (Some(210.0), Some(50.0), Some(-50.0)));
}

#[tokio::test(start_paused = true)]
async fn the_part_under_the_pointer_scrolls_and_not_what_is_inside_it() {
    let mut screen = document(200, 0);
    let mut controls = Controls::clone(screen.controls.as_ref().unwrap());
    let (outer, inner) = (Rect2D::new(0.0, 0.0, 800.0, 800.0), Rect2D::new(300.0, 300.0, 200.0, 200.0));
    controls.scroll_areas = vec![outer, inner, Rect2D::new(800.0, 0.0, 640.0, 900.0)];
    screen.controls = Some(Arc::new(controls));
    let world = world(silent()).showing(screen).start();
    for (pointer, x, y, delta_y) in [((100.0, 100.0), 50.0, 100.0, -100.0), ((400.0, 400.0), 100.0, 100.0, -25.0)] {
        *world.desktop.pointer.lock().unwrap() = Some(Point2D::new(pointer.0, pointer.1));
        world.engine.submit("scroll down", None).await;
        let scroll = world.desktop.executed.lock().unwrap().last().unwrap().0.clone();
        assert_eq!((scroll.x, scroll.y, scroll.delta_y), (Some(x), Some(y), Some(delta_y)));
    }
}

#[tokio::test(start_paused = true)]
async fn keep_scrolling_goes_on_until_it_is_stopped() {
    let setup = reading(silent(), 100_000, 1.0).config(|config| config.settle = ms(5));
    let world = setup.start();
    let turn = world.submit("keep scrolling down");
    until(|| world.desktop.count(Kind::Scroll) > 3).await;
    world.engine.interrupt("Stopped").await;
    let result = turn.await.unwrap();
    assert_eq!((result.end, result.can_continue), (TurnEnd::Cancelled, false));
    // It knows what was scrolled.
    let count = scrolled(&world).len();
    assert_eq!(world.engine.submit("too far", None).await.end, TurnEnd::Succeeded);
    assert_eq!(scrolled(&world)[count..], [34.0]);
}

#[tokio::test(start_paused = true)]
async fn a_scroll_leaves_a_task_that_was_cut_off_as_it_is() {
    let model = Model::answering(|context| {
        let is_new = context.user_instruction == "Fill in the form";
        Ok(if is_new { check(vec![wait(5_000)]) } else { done(vec![]) })
    });
    let world = reading(model, 200, 1.0).start();
    let turn = world.submit("Fill in the form");
    until(|| world.desktop.count(Kind::Wait) == 1).await;
    world.engine.interrupt("Stop").await;
    assert!(turn.await.unwrap().can_continue);
    let asked = world.model.calls();
    // The first finds nothing to scroll, and the second goes on with the first.
    for (said, end) in [("scroll up", TurnEnd::Failed), ("keep going", TurnEnd::Succeeded)] {
        let result = world.engine.submit(said, None).await;
        assert_eq!((result.end, result.can_continue, world.model.calls()), (end, false, asked), "{said}");
        assert_eq!(world.engine.unfinished().as_deref(), Some("Fill in the form"), "{said}");
    }
    world.engine.submit("continue", None).await;
    let told = world.model.contexts.lock().unwrap().last().unwrap().memory_context.clone();
    assert!(told.contains("cut off (Stop). It was: Fill in the form"), "{told}");
    assert_eq!(world.engine.unfinished(), None);
}

#[tokio::test(start_paused = true)]
async fn keep_going_after_a_scroll_of_the_model_is_for_the_model() {
    let world = reading(Model::script(vec![done(vec![scroll_at(180.0, 100.0)]), done(vec![])]), 200, 1.0).start();
    for said in ["Read this", "keep going"] {
        world.engine.submit(said, None).await;
    }
    assert_eq!((world.model.calls(), scrolled(&world).len()), (2, 1));
}

#[tokio::test(start_paused = true)]
async fn at_the_end_the_user_hears_that_nothing_moved() {
    let (_, result) = reading(silent(), 200, 1.0).run("scroll up").await;
    assert_eq!((result.end, result.reply.as_str()), (TurnEnd::Failed, "Nothing moved. This may be the end of it."));
}

#[tokio::test(start_paused = true)]
async fn a_scroll_with_more_steps_is_a_task_like_any_other() {
    // The view is at its end, but the click works.
    let world = reading(Model::script(vec![done(vec![]), done(vec![])]), 200, 1.0).start();
    let result = world.engine.submit("scroll up, then click Line 5", None).await;
    assert_eq!((result.end, world.model.calls()), (TurnEnd::Succeeded, 1), "{}", result.reply);
    world.engine.submit("more", None).await;
    assert_eq!((scrolled(&world).len(), world.model.calls()), (1, 2), "the click came after the scroll");
}

#[tokio::test(start_paused = true)]
async fn more_and_too_far_go_on_from_the_last_scroll() {
    let world = reading(silent(), 200, 1.0).start();
    for said in ["scroll down a page", "a bit more", "too far", "more"] {
        assert_eq!(world.engine.submit(said, None).await.end, TurnEnd::Succeeded, "{said}");
    }
    assert_eq!(scrolled(&world), [-191.0, -34.0, 34.0, 34.0]);
}

#[tokio::test(start_paused = true)]
async fn more_follows_a_window_that_moves_and_stays_inside_one_that_shrinks() {
    let shown = |window: Rect2D| {
        let mut screen = document(200, 0);
        let mut controls = Controls::clone(screen.controls.as_ref().unwrap());
        (controls.window, controls.scroll_areas) = (window, vec![window]);
        screen.controls = Some(Arc::new(controls));
        screen
    };
    let world = world(silent()).showing(shown(Rect2D::new(0.0, 0.0, 800.0, 800.0))).start();
    world.engine.submit("scroll down", None).await;
    let moved = Rect2D::new(400.0, 80.0, 800.0, 800.0);
    let shrunk = Rect2D::new(400.0, 80.0, 200.0, 200.0);
    for (window, x, y) in [(moved, 200.0, 120.0), (shrunk, 125.0, 45.0)] {
        world.screen.change(|now| now.controls = shown(window).controls);
        world.engine.submit("more", None).await;
        let scroll = world.desktop.executed.lock().unwrap().last().unwrap().0.clone();
        assert_eq!((scroll.x, scroll.y), (Some(x), Some(y)));
    }
}

#[tokio::test(start_paused = true)]
async fn more_of_something_else_is_for_the_model() {
    let (world, _) = reading(Model::script(vec![say("More of what?", done(vec![]))]), 200, 1.0).run("more").await;
    assert_eq!((world.model.calls(), scrolled(&world).len()), (1, 0));
}

#[tokio::test(start_paused = true)]
async fn to_the_bottom_goes_on_until_nothing_moves() {
    let (world, result) = reading(silent(), 400, 1.0).run("scroll to the bottom").await;
    assert_eq!(result.end, TurnEnd::Succeeded);
    assert!(sees(&world, "Line 399"));
}

#[tokio::test(start_paused = true)]
async fn the_model_may_go_on_for_as_long_as_the_view_moves_and_hears_how_far() {
    let model = Model::script(vec![check(vec![scroll_at(180.0, 100.0)]); 6]);
    let world = reading(model, 200, 1.0).max_steps(6).start();
    world.deny_more_steps(world.submit("Read all of it")).await;
    assert_eq!(world.desktop.count(Kind::Scroll), 6);
    let contexts = world.model.contexts.lock().unwrap();
    assert_eq!(contexts[1].previous_outcomes[0].detail, "The view moved down by 60 px of the screenshot");
}

#[tokio::test(start_paused = true)]
async fn a_window_that_goes_too_short_a_way_is_scrolled_on() {
    // GTK 4 goes about a fifth of the way.
    let model = Model::script(vec![check(vec![scroll_at(180.0, 100.0)]), done(vec![])]);
    let (world, _) = reading(model, 200, 0.2).run("Read on").await;
    assert_eq!(world.desktop.count(Kind::Scroll), 2);
    let contexts = world.model.contexts.lock().unwrap();
    assert_eq!(contexts[1].previous_outcomes[0].detail, "The view moved down by 60 px of the screenshot");
}

#[tokio::test(start_paused = true)]
async fn a_web_page_that_goes_a_short_way_is_not_scrolled_on() {
    // It is at its end, and the rest would move what is around it.
    let mut screen = document(200, 0);
    let mut controls = Controls::clone(screen.controls.as_ref().unwrap());
    controls.shows_web = true;
    screen.controls = Some(Arc::new(controls));
    let model = Model::script(vec![check(vec![scroll_at(180.0, 100.0)]), done(vec![])]);
    let setup = world(model).showing(screen).on_action(move |action, screen| {
        if action.kind == Kind::Scroll {
            let next = document(200, 12);
            let mut controls = Controls::clone(next.controls.as_ref().unwrap());
            controls.shows_web = true;
            (screen.controls, screen.shades) = (Some(Arc::new(controls)), next.shades);
        }
    });
    let (world, _) = setup.run("Read on").await;
    assert_eq!(world.desktop.count(Kind::Scroll), 1);
    let contexts = world.model.contexts.lock().unwrap();
    assert_eq!(contexts[1].previous_outcomes[0].detail, "The view moved down by 12 px of the screenshot");
}

#[tokio::test(start_paused = true)]
async fn a_window_that_went_all_the_way_before_is_not_scrolled_on_at_its_end() {
    let world = reading(silent(), 45, 1.0).start();
    for said in ["scroll down a page", "scroll down a page"] {
        assert_eq!(world.engine.submit(said, None).await.end, TurnEnd::Succeeded, "{said}");
    }
    assert_eq!(scrolled(&world), [-191.0, -191.0]);
}

#[tokio::test(start_paused = true)]
async fn a_distance_that_cannot_be_measured_is_not_told_as_if_it_were() {
    // So far that nothing of the view from before is left.
    let model = Model::script(vec![check(vec![scroll_at(180.0, 100.0)]), done(vec![])]);
    let (world, _) = reading(model, 400, 12.0).run("Read on").await;
    assert_eq!(world.desktop.count(Kind::Scroll), 1);
    let contexts = world.model.contexts.lock().unwrap();
    let detail = &contexts[1].previous_outcomes[0].detail;
    assert!(detail.starts_with("Asked for 60 px of the screenshot down. How far the view went is not known"), "{detail}");
}

#[tokio::test(start_paused = true)]
async fn a_search_stops_where_the_text_is_even_if_the_window_scrolls_too_far() {
    for gain in [1.0, 1.8] {
        let model = Model::script(vec![check(vec![scroll_to("line 150")]), done(vec![])]);
        let (world, result) = reading(model, 400, gain).run("Find line 150").await;
        assert_eq!((result.end, world.model.calls()), (TurnEnd::Succeeded, 2));
        assert!(result.outcomes[0].succeeded, "{:?}", result.outcomes);
        assert!(sees(&world, "Line 150"), "{gain}: {:?}", result.outcomes);
    }
}

#[tokio::test(start_paused = true)]
async fn a_search_goes_past_what_was_in_view_from_the_start() {
    for gain in [1.0, 1.8] {
        let model = Model::script(vec![check(vec![scroll_to("Reply")]), done(vec![])]);
        let (world, result) = reading(model, 400, gain).run("Go to the next reply").await;
        assert!(result.outcomes[0].succeeded, "{:?}", result.outcomes);
        assert!(sees(&world, "Line 59") && sees(&world, "Reply"), "{gain}: {:?}", scrolled(&world));
    }
}

#[tokio::test(start_paused = true)]
async fn a_search_to_the_side_stays_on_its_line() {
    let mut screen = document(200, 0);
    let mut controls = Controls::clone(screen.controls.as_ref().unwrap());
    controls.scroll_areas = vec![Rect2D::new(0.0, 0.0, 1000.0, 800.0)];
    screen.controls = Some(Arc::new(controls));
    let action = DesktopAction { delta_x: Some(-1.0), delta_y: None, ..scroll_to("Total") };
    let (world, _) = world(Model::script(vec![check(vec![action]), done(vec![])])).showing(screen).run("Find the total").await;
    let step = world.desktop.executed.lock().unwrap()[0].0.clone();
    assert_eq!((step.kind, step.delta_x, step.delta_y), (Kind::Scroll, Some(-75.0), None));
}

#[tokio::test(start_paused = true)]
async fn a_search_without_result_is_told_to_the_model() {
    let model = Model::script(vec![check(vec![scroll_to("Appendix")]), done(vec![])]);
    let (world, _) = reading(model, 100, 1.0).run("Find the appendix").await;
    let contexts = world.model.contexts.lock().unwrap();
    assert_eq!(contexts[1].previous_outcomes[0].detail, "Reached the end without “Appendix” in any text that this window tells");
}

#[tokio::test(start_paused = true)]
async fn undoing_a_scroll_goes_back_only_as_far_as_the_view_went() {
    let ground = form(None).ground;
    let world = reading(silent(), 45, 1.0).start();
    world.screen.change(|now| now.ground = ground);
    for said in ["scroll down a page", "scroll down a page", "undo that", "undo that"] {
        assert_eq!(world.engine.submit(said, None).await.end, TurnEnd::Succeeded, "{said}");
    }
    assert_eq!(scrolled(&world), [-191.0, -191.0, 34.0, 191.0]);
    assert!(sees(&world, "Line 0"));

    // A scroll at the end moves nothing, so there is nothing of it to undo.
    world.engine.submit("scroll up", None).await;
    let result = world.engine.submit("undo that", None).await;
    assert!(result.reply.contains("no step of mine"), "{}", result.reply);
}
