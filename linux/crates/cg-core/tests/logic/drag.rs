use cg_core::drag_gesture::{DragEvent, DragPhase, DragPhase::*, DragStep, plan};
use cg_core::models::{Point2D, Rect2D};

const DISPLAY: Rect2D = Rect2D::new(0.0, 0.0, 2560.0, 1440.0);

fn drag(from: (f64, f64), to: (f64, f64)) -> Vec<DragStep> {
    plan(Point2D::new(from.0, from.1), Point2D::new(to.0, to.1), Some(DISPLAY))
}

fn during(steps: &[DragStep], phase: DragPhase) -> Vec<DragStep> {
    steps.iter().filter(|s| s.phase == phase).copied().collect()
}

fn total_ms(steps: &[DragStep]) -> f64 {
    steps.iter().map(|s| s.pause_after_ms).sum()
}

#[test]
fn a_gesture_presses_and_releases_once_exactly_on_its_ends() {
    let (start, target) = (Point2D::new(300.0, 700.0), Point2D::new(1500.0, 420.0));
    let steps = plan(start, target, Some(DISPLAY));
    let [approach, press, drags @ .., before_release, release] = steps.as_slice() else { panic!() };
    assert_eq!((approach.event, press.event, press.point), (DragEvent::Move, DragEvent::Down, start));
    assert_eq!((release.event, release.point, before_release.point), (DragEvent::Up, target, target));
    assert!(drags.iter().chain([before_release]).all(|s| s.event == DragEvent::Drag));
    let mut phases: Vec<_> = steps.iter().map(|s| s.phase).collect();
    phases.dedup();
    assert_eq!(phases, [Approach, Press, Lift, Travel, Hover, Release]);
}

#[test]
fn source_and_target_get_time_to_react() {
    let (start, target) = (Point2D::new(300.0, 700.0), Point2D::new(1500.0, 420.0));
    let steps = plan(start, target, Some(DISPLAY));
    assert!(steps[0].pause_after_ms >= 50.0 && steps[1].pause_after_ms >= 100.0);

    let lift = during(&steps, Lift);
    assert!(lift.len() >= 3 && lift.iter().all(|s| s.point.distance(start) <= 12.0));
    let picked_up = lift.last().unwrap();
    assert!(picked_up.point.distance(start) >= 6.0 && picked_up.pause_after_ms >= 120.0);

    let hover = during(&steps, Hover);
    let (dwell, moves) = hover.split_last().unwrap();
    assert!(moves.len() >= 5 && hover.iter().all(|s| s.point.distance(target) <= 4.5));
    assert!(moves.windows(2).all(|w| w[0].point != w[1].point), "each one must be a real move");
    assert!(total_ms(moves) >= 250.0 && dwell.pause_after_ms >= 200.0);
    assert!((900.0..=2_200.0).contains(&total_ms(&steps)));
}

#[test]
fn travel_is_smooth_and_stays_on_the_display() {
    let steps = drag((20.0, 1420.0), (2540.0, 20.0));
    let start = steps[0].point;
    let mut before = during(&steps, Lift).last().unwrap().point;
    let travel = during(&steps, Travel);
    assert!((12..=80).contains(&travel.len()));
    for step in travel {
        assert!(step.point.distance(before) <= 80.0, "jumped to {:?}", step.point);
        assert!(step.point.distance(start) >= before.distance(start) - 0.001, "went back to {:?}", step.point);
        before = step.point;
    }
    assert!(steps.iter().all(|s| s.point.x < DISPLAY.max_x() && s.point.y < DISPLAY.max_y() && DISPLAY.contains(s.point)));
    assert!(total_ms(&steps) <= 2_200.0);
    assert!(during(&drag((100.0, 100.0), (1100.0, 100.0)), Travel).len() >= 50);
}

#[test]
fn short_drags_do_not_overshoot() {
    let steps = drag((400.0, 400.0), (408.0, 400.0));
    let on_the_way = |s: &&DragStep| matches!(s.phase, Lift | Travel);
    assert!(steps.iter().filter(on_the_way).all(|s| (399.999..=408.001).contains(&s.point.x)));

    let nowhere = drag((400.0, 400.0), (400.0, 400.0));
    assert!(nowhere.iter().filter(|s| s.phase != Hover).all(|s| s.point == Point2D::new(400.0, 400.0)));
}

#[test]
fn drags_to_a_corner_or_on_another_display_stay_inside_it() {
    let corner = drag((600.0, 600.0), (0.0, 0.0));
    assert!(corner.iter().all(|s| s.point.x >= 0.0 && s.point.y >= 0.0));
    assert_eq!(corner.last().unwrap().point, Point2D::new(0.0, 0.0));

    let left = Rect2D::new(-1920.0, -200.0, 1920.0, 1080.0);
    let steps = plan(Point2D::new(-1800.0, 0.0), Point2D::new(-100.0, 600.0), Some(left));
    assert!(steps.iter().all(|s| left.contains(s.point) && s.point.x < 0.0));
}
