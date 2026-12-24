//! The wall-clock schedule that moves the real pointer along a [`PointerTrajectory`].
//!
//! One schedule drives both the synthetic pointer events and the pointer drawn on screen, so the
//! position shown is the position that receives input. Positions follow elapsed time, not frames: a
//! late frame skips ahead, and every schedule ends exactly on the target.

use crate::models::{Point2D, Rect2D};
use crate::pointer_trajectory::PointerTrajectory;

/// Shortest visible travel in seconds, so short hops still read as motion.
pub const MIN_DURATION: f64 = 0.06;
/// Longest travel in seconds, so a move never holds up its action.
pub const MAX_DURATION: f64 = 0.09;
/// Moves up to this distance are one event.
const JUMP_DISTANCE: f64 = 2.0;
/// Largest distance between the reported pointer and the target that counts as arrived.
pub const ARRIVAL_TOLERANCE: f64 = 1.0;

#[derive(Debug, Clone)]
pub struct PointerGlide {
    pub start: Point2D,
    pub target: Point2D,
    duration: f64,
    path: Option<PointerTrajectory>,
}

impl PointerGlide {
    /// Reduced motion, tiny distances and displays the trajectory cannot route through all become
    /// a direct jump, so a schedule always exists.
    pub fn new(start: Point2D, target: Point2D, displays: &[Rect2D], reduce_motion: bool) -> Self {
        let distance = start.distance(target);
        let path = (!reduce_motion && distance.is_finite() && distance > JUMP_DISTANCE)
            .then(|| PointerTrajectory::new(start, target, displays))
            .flatten()
            .filter(|path| path.duration() > 0.0);
        let duration = path.as_ref().map_or(0.0, |p| p.duration().clamp(MIN_DURATION, MAX_DURATION));
        Self { start, target, duration, path }
    }

    /// Travel time in seconds; zero for a jump.
    pub fn duration(&self) -> f64 {
        self.duration
    }

    pub fn is_finished(&self, elapsed: f64) -> bool {
        elapsed.is_nan() || elapsed >= self.duration
    }

    /// The pointer position after `elapsed` seconds.
    pub fn position(&self, elapsed: f64) -> Point2D {
        match &self.path {
            Some(path) if !self.is_finished(elapsed) => path.position(elapsed / self.duration * path.duration()),
            _ => self.target,
        }
    }

    pub fn has_arrived(location: Point2D, target: Point2D) -> bool {
        location.distance(target) <= ARRIVAL_TOLERANCE
    }
}
