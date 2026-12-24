use cg_core::models::{Point2D, Rect2D};
use cg_core::pointer_glide::{ARRIVAL_TOLERANCE, MAX_DURATION, MIN_DURATION, PointerGlide};
use cg_core::pointer_trajectory::PointerTrajectory;

const MAX_TRAJECTORY: f64 = 0.090;
const SINGLE: [Rect2D; 1] = [Rect2D::new(0.0, 0.0, 1440.0, 900.0)];

fn p(x: f64, y: f64) -> Point2D {
    Point2D::new(x, y)
}

fn on_display(point: Point2D, displays: &[Rect2D]) -> bool {
    displays.iter().any(|d| d.contains(point))
}

/// `count` + 1 evenly timed samples, checked to start and end exactly and to stay on the displays.
fn samples(start: Point2D, target: Point2D, displays: &[Rect2D], count: u32) -> Vec<Point2D> {
    let path = PointerTrajectory::new(start, target, displays).expect("a route exists");
    assert!(path.duration() > 0.0 && path.duration() <= MAX_TRAJECTORY);
    let samples: Vec<_> = (0..=count).map(|i| path.position(path.duration() * f64::from(i) / f64::from(count))).collect();
    assert_eq!((samples[0], samples[count as usize]), (start, target));
    for sample in &samples {
        assert!(on_display(*sample, displays), "{sample:?} is on no display");
    }
    samples
}

#[test]
fn times_outside_the_move_give_its_exact_ends() {
    let (start, target) = (p(120.25, 210.5), p(1180.75, 690.125));
    let path = PointerTrajectory::new(start, target, &SINGLE).unwrap();
    for elapsed in [0.0, -0.05, f64::NEG_INFINITY, f64::NAN] {
        assert_eq!(path.position(elapsed), start, "{elapsed}");
    }
    for elapsed in [path.duration(), path.duration() + 0.5, f64::INFINITY] {
        assert_eq!(path.position(elapsed), target, "{elapsed}");
    }
    let still = PointerTrajectory::new(start, start, &SINGLE).unwrap();
    assert_eq!((still.duration(), still.position(0.05)), (0.0, start));
}

#[test]
fn a_move_starts_and_ends_gently_and_never_goes_back() {
    let path = samples(p(150.0, 450.0), p(1250.0, 450.0), &SINGLE, 200);
    assert!(path.windows(2).all(|w| w[1].x >= w[0].x - 1e-9 && w[1].x <= 1250.0 + 1e-9));
    let moved = |from: usize, to: usize| path[from].distance(path[to]);
    let (first, middle, last) = (moved(0, 20), moved(80, 120), moved(180, 200));
    assert!(first < 1100.0 * 0.015 && last < 1100.0 * 0.015 && middle > 1100.0 * 0.32);
    assert!((first - last).abs() < 1.0);
    assert!(moved(99, 100) > 10.0 * moved(2, 3) && moved(99, 100) > 10.0 * moved(197, 198));
}

#[test]
fn the_arc_grows_with_distance_and_is_always_the_same() {
    let bend = |from: f64, to: f64| {
        let path = samples(p(from, 450.0), p(to, 450.0), &SINGLE, 100);
        assert_eq!(path, samples(p(from, 450.0), p(to, 450.0), &SINGLE, 100));
        path.iter().map(|s| (s.y - 450.0).abs()).fold(0.0, f64::max)
    };
    let (short, medium, long) = (bend(500.0, 508.0), bend(400.0, 700.0), bend(100.0, 1300.0));
    assert!(short <= 0.1 && (4.0..=20.0).contains(&medium) && long > medium && long <= 32.5, "{short} {medium} {long}");
}

#[test]
fn longer_moves_take_longer_up_to_the_limit() {
    let displays: Vec<_> = (-1..3).map(|i| Rect2D::new(2560.0 * f64::from(i), 0.0, 2560.0, 1440.0)).collect();
    let duration =
        |distance| PointerTrajectory::new(p(-2400.0, 700.0), p(-2400.0 + distance, 700.0), &displays).unwrap().duration();
    let durations = [0.0, 5.0, 40.0, 150.0, 500.0, 1500.0, 4000.0, 9000.0].map(duration);
    assert_eq!(durations[0], 0.0);
    assert!(durations[..6].is_sorted_by(|a, b| a < b) && durations.is_sorted() && durations[7] <= MAX_TRAJECTORY);
}

#[test]
fn moves_along_an_edge_bend_inwards() {
    let middle = |from, to| samples(from, to, &SINGLE, 100)[50];
    assert!(middle(p(200.0, 0.0), p(1200.0, 0.0)).y > 5.0);
    assert!(middle(p(200.0, 6.0), p(1200.0, 6.0)).y > 11.0);
    assert!(middle(p(200.0, 900.0), p(1200.0, 900.0)).y < 895.0);
    assert!(middle(p(0.0, 100.0), p(0.0, 800.0)).x > 5.0);
    assert!(middle(p(1440.0, 100.0), p(1440.0, 800.0)).x < 1435.0);
    samples(p(-44.0, -280.0), p(-44.0, 280.0), &[Rect2D::new(-50.0, -300.0, 12.0, 600.0)], 120);
}

#[test]
fn routes_avoid_the_empty_corners_between_displays() {
    // The straight line from the left display would pass below it, where there is no screen.
    let side_by_side = [Rect2D::new(-1920.0, -400.0, 1920.0, 1080.0), Rect2D::new(0.0, 0.0, 1440.0, 900.0)];
    samples(p(-600.0, 340.0), p(700.0, 340.0), &side_by_side, 250);
    let routed = samples(p(-1500.0, -350.0), p(200.0, 850.0), &side_by_side, 400);
    assert!(routed.iter().all(|s| s.distance(p(0.0, 680.0)) >= 8.0), "too close to the corner");
    let crossing = routed.windows(2).find(|w| w[0].x <= 0.0 && w[1].x > 0.0).unwrap();
    assert!(crossing.iter().all(|s| (10.0..670.0).contains(&s.y)), "{crossing:?}");

    let stacked = [Rect2D::new(-240.0, -1080.0, 1920.0, 1080.0), Rect2D::new(0.0, 0.0, 1440.0, 900.0)];
    samples(p(-200.0, -100.0), p(100.0, 800.0), &stacked, 400);
}

#[test]
fn routes_may_need_a_third_display() {
    let u_shape =
        [Rect2D::new(0.0, 0.0, 500.0, 1000.0), Rect2D::new(500.0, 0.0, 500.0, 300.0), Rect2D::new(1000.0, 0.0, 500.0, 1000.0)];
    let path = samples(p(250.0, 900.0), p(1250.0, 900.0), &u_shape, 500);
    assert!(path.iter().any(|s| (520.0..980.0).contains(&s.x)));

    let overlapping = [Rect2D::new(0.0, 0.0, 1000.0, 800.0), Rect2D::new(800.0, 200.0, 1000.0, 800.0)];
    samples(p(100.0, 50.0), p(1700.0, 250.0), &overlapping, 300);

    let island = [SINGLE[0], Rect2D::new(2000.0, 0.0, 1440.0, 900.0)];
    let local = samples(p(100.0, 100.0), p(900.0, 700.0), &island, 100);
    assert!(local.iter().all(|s| SINGLE[0].contains(*s)));
}

#[test]
fn impossible_moves_have_no_trajectory() {
    let (a, b) = (p(100.0, 100.0), p(500.0, 500.0));
    let none = |from, to, displays: &[Rect2D]| {
        assert!(PointerTrajectory::new(from, to, displays).is_none(), "{from:?} {to:?} {displays:?}")
    };
    none(a, b, &[]);
    for (x, y, width, height) in [
        (0.0, 0.0, 0.0, 900.0),
        (0.0, 0.0, 1440.0, -900.0),
        (f64::NAN, 0.0, 1440.0, 900.0),
        (0.0, f64::INFINITY, 1440.0, 900.0),
        (0.0, 0.0, f64::INFINITY, 900.0),
        (f64::MAX, 0.0, f64::MAX, 900.0),
    ] {
        none(a, b, &[SINGLE[0], Rect2D::new(x, y, width, height)]);
    }
    for bad in [p(f64::NAN, 100.0), p(100.0, f64::NEG_INFINITY), p(-1.0, 100.0), p(1441.0, 100.0)] {
        none(bad, b, &SINGLE);
        none(a, bad, &SINGLE);
    }
    none(p(100.0, 450.0), p(2000.0, 450.0), &[SINGLE[0], Rect2D::new(1441.0, 0.0, 1440.0, 900.0)]);
    let corner = [Rect2D::new(0.0, 0.0, 1000.0, 1000.0), Rect2D::new(1000.0, 1000.0, 1000.0, 1000.0)];
    none(p(500.0, 500.0), p(1500.0, 1500.0), &corner);
    let huge = [Rect2D::new(-1e308, 0.0, 1e308, 1000.0), Rect2D::new(0.0, 0.0, 1e308, 1000.0)];
    none(p(-1e308, 500.0), p(1e308, 500.0), &huge);
}

// Glides

const DESK: [Rect2D; 3] = [
    Rect2D::new(0.0, 0.0, 1512.0, 982.0),
    Rect2D::new(1512.0, -300.0, 2560.0, 1440.0),
    Rect2D::new(-1920.0, 100.0, 1920.0, 1080.0),
];

/// Repeatable pseudo-random numbers from 0 to 1.
struct Random(u64);

impl Random {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as f64 / (1_u64 << 31) as f64
    }

    fn point(&mut self) -> Point2D {
        let display = DESK[(self.next() * 3.0) as usize];
        p(display.x + self.next() * display.width * 0.999, display.y + self.next() * display.height * 0.999)
    }
}

#[test]
fn a_glide_ends_exactly_on_its_target_even_when_frames_stall() {
    let mut random = Random(7);
    for _ in 0..1_000 {
        let (start, target) = (random.point(), random.point());
        let glide = PointerGlide::new(start, target, &DESK, false);
        assert_eq!(glide.position(glide.duration() + 5.0), target);
        if start.distance(target) > 2.0 {
            assert!((MIN_DURATION..=MAX_DURATION).contains(&glide.duration()), "{start:?} to {target:?}");
            assert_eq!(glide.position(0.0), start);
        }
        let mut elapsed = 0.0;
        while !glide.is_finished(elapsed) {
            assert!(on_display(glide.position(elapsed), &DESK));
            elapsed += 1.0 / 120.0 + if random.next() < 0.1 { random.next() * 0.4 } else { 0.0 };
        }
        assert_eq!(glide.position(elapsed), target);
    }
}

#[test]
fn a_glide_becomes_a_jump_when_it_cannot_or_should_not_move() {
    let start = p(300.0, 300.0);
    for (target, reduce_motion) in [(p(900.0, 700.0), true), (p(301.5, 300.5), false), (p(99_999.0, 99_999.0), false)] {
        let glide = PointerGlide::new(start, target, &DESK, reduce_motion);
        assert_eq!((glide.duration(), glide.position(0.0)), (0.0, target));
    }
}

#[test]
fn arrival_allows_for_rounding_only() {
    let target = p(100.0, 100.0);
    assert!(PointerGlide::has_arrived(p(100.0 + ARRIVAL_TOLERANCE * 0.7, 100.0 + ARRIVAL_TOLERANCE * 0.7), target));
    assert!(!PointerGlide::has_arrived(p(101.5, 100.0), target));
    assert!(!PointerGlide::has_arrived(p(f64::NAN, 100.0), target));
}
