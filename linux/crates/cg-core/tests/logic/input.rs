use cg_core::coordinates::{ImageMapping, difference_hash, hash_distance};
use cg_core::held_input::{HeldInput::*, HeldInputs};
use cg_core::key_chord::{KeyChord, Modifier};
use cg_core::models::{DesktopAction, DesktopActionKind, DisplayDescriptor, LatencySummary, Point2D, Rect2D};
use cg_core::stroke::resample;

#[test]
fn image_pixels_map_to_any_display() {
    let display = |x, width, height| DisplayDescriptor {
        id: 1,
        bounds: Rect2D::new(x, 0.0, width, height),
        scale_factor: 1.25,
        is_primary: false,
    };
    let (main, left) = (display(0.0, 1512.0, 982.0), display(-1920.0, 1920.0, 1080.0));
    let on_main = ImageMapping { image_width: 1440, image_height: 900, display: &main };
    let on_left = ImageMapping { image_width: 1920, image_height: 1080, display: &left };
    assert_eq!(on_main.to_screen(Point2D::new(720.0, 450.0)), Point2D::new(756.0, 491.0));
    assert_eq!(on_left.to_screen(Point2D::new(960.0, 540.0)), Point2D::new(-960.0, 540.0));
    assert_eq!(on_left.to_display(Point2D::new(960.0, 540.0)), Point2D::new(960.0, 540.0));
    assert_eq!(on_main.rect_to_display(Rect2D::new(0.0, 0.0, 720.0, 450.0)), Rect2D::new(0.0, 0.0, 756.0, 491.0));

    let outside = on_main.to_screen(Point2D::new(99_999.0, -50.0));
    assert!(outside.x < main.bounds.max_x() && outside.y == 0.0);
    assert_eq!(ImageMapping { image_width: 0, ..on_left }.to_screen(Point2D::new(5.0, 5.0)), Point2D::new(-1920.0, 0.0));
}

#[test]
fn the_frame_hash_follows_the_picture() {
    let mut picture = [0_u8; 72];
    for (at, luma) in picture.iter_mut().enumerate() {
        *luma = (at % 9 * 20) as u8;
    }
    assert_eq!(difference_hash(&picture), !0);
    picture[0] = 255;
    assert_eq!(hash_distance(difference_hash(&picture), !0), 1);
}

#[test]
fn held_inputs_are_released_once_and_last_pressed_first() {
    let held = HeldInputs::default();
    held.press(Key(29));
    held.press(Key(46));
    held.press(Button(272));
    held.press(Key(29));
    held.release(Key(46));
    assert_eq!(held.drain(), [Button(272), Key(29)]);
    assert!(held.drain().is_empty());
}

#[test]
fn key_names_are_read_the_way_models_write_them() {
    let chord = |key: &str, modifiers: &[&str]| {
        KeyChord::parse(key, &modifiers.iter().map(|m| (*m).to_owned()).collect::<Vec<_>>())
            .map(|c| (c.key, c.modifiers.into_iter().collect::<Vec<_>>()))
    };
    let plain = |key: &str| Some((key.to_owned(), vec![]));
    for (written, key) in [
        ("ArrowDown", "down"),
        ("up_arrow", "up"),
        ("pgdn", "pagedown"),
        ("spacebar", "space"),
        (" ", "space"),
        ("del", "delete"),
        ("Enter", "return"),
        ("F5", "f5"),
        ("+", "+"),
        ("ñ", "ñ"),
        ("A", "a"),
    ] {
        assert_eq!(chord(written, &[]), plain(key), "{written}");
    }
    let main_shift_g = KeyChord { key: "g".into(), modifiers: [Modifier::MAIN, Modifier::Shift].into() };
    assert_eq!(KeyChord::parse("cmd+shift+g", &[]), Some(main_shift_g));
    assert_eq!(chord("ctrl++", &["alt"]), Some(("+".into(), vec![Modifier::Ctrl, Modifier::Alt])));
    for unknown in ["f13", "hyperspace", ""] {
        assert_eq!(chord(unknown, &[]), None, "{unknown}");
    }
    assert_eq!(chord("a", &["hyper"]), None, "an unknown modifier must not be dropped silently");
}

#[test]
fn an_action_without_a_start_happens_at_its_end() {
    let hover = DesktopAction { to_x: Some(420.0), to_y: Some(260.0), ..DesktopAction::new(DesktopActionKind::Move) };
    assert_eq!(hover.primary_point(), Some(Point2D::new(420.0, 260.0)));
}

#[test]
fn strokes_become_smooth_paths_through_their_ends() {
    let bounds = Some(Rect2D::new(0.0, 0.0, 1440.0, 900.0));
    let points = |list: &[(f64, f64)]| list.iter().map(|(x, y)| Point2D::new(*x, *y)).collect::<Vec<_>>();

    let arc = points(&[(100.0, 200.0), (160.0, 120.0), (240.0, 120.0), (300.0, 200.0)]);
    let path = resample(&arc, bounds);
    assert!(path.len() >= 25 && path.windows(2).all(|w| w[0].distance(w[1]) < 12.0));
    assert!(path[0].distance(arc[0]) < 0.5 && path.last().unwrap().distance(arc[3]) < 0.5);
    let top = path.iter().map(|p| p.y).fold(f64::MAX, f64::min);
    assert!((95.0..125.0).contains(&top), "{top}");

    let circle: Vec<_> = (0..=12)
        .map(|i| f64::from(i) * std::f64::consts::TAU / 12.0)
        .map(|a| Point2D::new(400.0 + 80.0 * a.cos(), 400.0 + 80.0 * a.sin()))
        .collect();
    let path = resample(&circle, bounds);
    assert!(path.len() >= 55 && path[0].distance(*path.last().unwrap()) < 0.5);
    let round = |p: &Point2D| (p.distance(Point2D::new(400.0, 400.0)) - 80.0).abs() < 2.5;
    assert!(path.iter().all(round));

    assert_eq!(resample(&points(&[(250.0, 250.0)]), bounds).len(), 2, "a dot needs a tiny drag to be drawn");
    assert!(resample(&[], bounds).is_empty());
    let long = points(&[(0.0, 0.0), (1400.0, 10.0), (0.0, 20.0), (1400.0, 30.0), (0.0, 40.0), (1400.0, 50.0)]);
    assert!(resample(&long, bounds).len() <= 260);
}

#[test]
fn latencies_are_summarised() {
    let summary = LatencySummary::compute(&(1..=10).map(|n| f64::from(n) * 10.0).collect::<Vec<_>>());
    assert_eq!((summary.count, summary.p50_ms, summary.p95_ms, summary.mean_ms), (10, 50.0, 100.0, 55.0));
    assert_eq!(LatencySummary::compute(&[]), LatencySummary::default());
}
