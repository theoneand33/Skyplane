//! Plans the pointer events of a press-drag-release gesture.
//!
//! Drag and drop is asynchronous on both ends. The source starts a drag only after it has handled
//! the press and a move past its threshold. The destination, often a web page, must answer that it
//! accepts the drop before the button is released, or the drop is rejected. The pauses give each
//! side that time while a whole gesture stays under about two seconds.

use crate::models::{Point2D, Rect2D};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DragPhase {
    /// Move the idle pointer onto the source and let its hover state settle.
    Approach,
    /// Press long enough to be a press and not a click.
    Press,
    /// Small moves that cross the source's drag threshold.
    Lift,
    Travel,
    /// Small moves over the target so its drop zone reacts and arms itself.
    Hover,
    Release,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DragEvent {
    Move,
    Down,
    Drag,
    Up,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DragStep {
    pub event: DragEvent,
    /// Global screen point.
    pub point: Point2D,
    pub phase: DragPhase,
    /// Time to wait after sending this event.
    pub pause_after_ms: f64,
}

const APPROACH_SETTLE_MS: f64 = 60.0;
const PRESS_HOLD_MS: f64 = 110.0;
/// Distances from the press point, along the drag, of the lift moves.
const LIFT_OFFSETS: [f64; 4] = [2.0, 4.0, 7.0, 11.0];
const LIFT_INTERVAL_MS: f64 = 16.0;
/// Pause after the last lift move, so the drag can start before the travel.
const PICKUP_PAUSE_MS: f64 = 140.0;
/// Largest distance between two travel events.
const TRAVEL_SPACING: f64 = 18.0;
const TRAVEL_STEPS: (usize, usize) = (12, 80);
const TRAVEL_INTERVAL_MS: f64 = 9.0;
const HOVER_OFFSETS: [Point2D; 7] = [
    Point2D::new(3.0, 0.0),
    Point2D::new(0.0, 3.0),
    Point2D::new(-3.0, 0.0),
    Point2D::new(0.0, -3.0),
    Point2D::new(2.0, 2.0),
    Point2D::new(-2.0, -2.0),
    Point2D::new(1.0, 0.0),
];
const HOVER_INTERVAL_MS: f64 = 45.0;
/// Time spent still on the target before the release.
const DROP_DWELL_MS: f64 = 240.0;
const RELEASE_SETTLE_MS: f64 = 60.0;

/// Plans a gesture that starts and ends exactly on the two points. Points in between stay inside
/// `bounds`, the display the gesture runs on.
pub fn plan(start: Point2D, target: Point2D, bounds: Option<Rect2D>) -> Vec<DragStep> {
    let mut steps = vec![
        DragStep { event: DragEvent::Move, point: start, phase: DragPhase::Approach, pause_after_ms: APPROACH_SETTLE_MS },
        DragStep { event: DragEvent::Down, point: start, phase: DragPhase::Press, pause_after_ms: PRESS_HOLD_MS },
    ];
    let mut drag = |point, phase, pause_after_ms| {
        steps.push(DragStep { event: DragEvent::Drag, point, phase, pause_after_ms });
    };

    let distance = start.distance(target);
    let direction = if distance >= 1.0 {
        Point2D::new((target.x - start.x) / distance, (target.y - start.y) / distance)
    } else {
        Point2D::new(1.0, 0.0)
    };
    // On short drags, such as a slider, the lift stays well inside the path and never overshoots.
    let mut lifted = start;
    for (index, offset) in LIFT_OFFSETS.iter().enumerate() {
        let offset = offset.min(distance * 0.4);
        lifted = clamp(Point2D::new(start.x + direction.x * offset, start.y + direction.y * offset), bounds);
        let last = index == LIFT_OFFSETS.len() - 1;
        drag(lifted, DragPhase::Lift, if last { PICKUP_PAUSE_MS } else { LIFT_INTERVAL_MS });
    }

    let count = ((lifted.distance(target) / TRAVEL_SPACING).ceil() as usize).clamp(TRAVEL_STEPS.0, TRAVEL_STEPS.1);
    for index in 1..count {
        let t = ease(index as f64 / count as f64);
        let point = Point2D::new(lifted.x + (target.x - lifted.x) * t, lifted.y + (target.y - lifted.y) * t);
        drag(point, DragPhase::Travel, TRAVEL_INTERVAL_MS);
    }
    drag(target, DragPhase::Travel, TRAVEL_INTERVAL_MS);

    for offset in HOVER_OFFSETS {
        let point = clamp(Point2D::new(target.x + offset.x, target.y + offset.y), bounds);
        drag(point, DragPhase::Hover, HOVER_INTERVAL_MS);
    }
    drag(target, DragPhase::Hover, DROP_DWELL_MS);
    steps.push(DragStep { event: DragEvent::Up, point: target, phase: DragPhase::Release, pause_after_ms: RELEASE_SETTLE_MS });
    steps
}

/// Quintic ease-in-out: no speed and no acceleration at either end.
fn ease(t: f64) -> f64 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

fn clamp(point: Point2D, bounds: Option<Rect2D>) -> Point2D {
    let Some(b) = bounds else { return point };
    Point2D::new(
        point.x.max(b.min_x()).min((b.max_x() - 1.0).max(b.min_x())),
        point.y.max(b.min_y()).min((b.max_y() - 1.0).max(b.min_y())),
    )
}
