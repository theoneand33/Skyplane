use super::{Executor, failed, pause};
use crate::input::LEFT_BUTTON;
use cg_core::drag_gesture::{self, DragEvent, DragPhase};
use cg_core::held_input::HeldInput;
use cg_core::models::{Point2D, Rect2D};
use cg_core::ports::DesktopError;
use cg_core::stroke;
use tokio_util::sync::CancellationToken;

const BUTTON: HeldInput = HeldInput::Button(LEFT_BUTTON);

impl Executor {
    pub(super) async fn drag(
        &self,
        from: Point2D,
        to: Point2D,
        display: Rect2D,
        action: &str,
        cancel: &CancellationToken,
    ) -> Result<(), DesktopError> {
        self.bring_pointer(from, action, cancel).await?;
        self.resting.send_replace(None);
        for step in drag_gesture::plan(from, to, Some(display)) {
            match step.event {
                // The pointer is already there. Moving it again would hide that the user took over.
                DragEvent::Move if step.phase == DragPhase::Approach => {}
                DragEvent::Move => self.input.move_to(step.point).map_err(failed)?,
                DragEvent::Drag => self.drag_to(step.point)?,
                DragEvent::Down => {
                    self.confirm_pointer(step.point, cancel).await?;
                    self.press(BUTTON)?;
                }
                DragEvent::Up => self.release(BUTTON)?,
            }
            pause(step.pause_after_ms, cancel).await?;
        }
        self.resting.send_replace(Some(to));
        Ok(())
    }

    /// Draws strokes with the button held. Returns how many points they had.
    pub(super) async fn draw(
        &self,
        strokes: &[Vec<Point2D>],
        display: Rect2D,
        cancel: &CancellationToken,
    ) -> Result<usize, DesktopError> {
        let mut drawn = 0;
        for stroke in strokes {
            let points = stroke::resample(stroke, Some(display));
            let (Some(first), Some(last)) = (points.first(), points.last()) else { continue };
            if drawn > 0 {
                // Lets a canvas finish the last shape.
                pause(42.0, cancel).await?;
            }
            self.glide(*first, cancel).await?;
            self.resting.send_replace(None);
            self.press(BUTTON)?;
            pause(16.0, cancel).await?;
            for point in &points[1..] {
                self.drag_to(*point)?;
                pause(if points.len() > 120 { 4.5 } else { 6.0 }, cancel).await?;
            }
            pause(16.0, cancel).await?;
            self.release(BUTTON)?;
            self.resting.send_replace(Some(*last));
            drawn += points.len();
        }
        Ok(drawn)
    }

    /// Moves with the button held. Stops if an interruption has released it.
    fn drag_to(&self, to: Point2D) -> Result<(), DesktopError> {
        if !self.held.is_held(BUTTON) {
            return Err(DesktopError::Cancelled);
        }
        self.input.move_to(to).map_err(failed)
    }
}
