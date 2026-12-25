use super::{Executor, failed, pause, show};
use crate::input::{LEFT_BUTTON, RIGHT_BUTTON};
use cg_core::held_input::HeldInput;
use cg_core::key_chord::{KeyChord, Modifier};
use cg_core::models::{DesktopActionKind, Point2D, Rect2D};
use cg_core::pointer_glide::PointerGlide;
use cg_core::ports::DesktopError;
use cg_core::trace::{self, Stage};
use std::time::Duration;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

const GLIDE_INTERVAL: Duration = Duration::from_micros(8_333);
/// How long the desktop may take to report the pointer on its target.
const ARRIVAL_LIMIT: Duration = Duration::from_millis(60);
/// A game that looks at the button 60 times a second must see a tap.
const TAP_MS: f64 = 20.0;

impl Executor {
    /// `held` are the keys that are down meanwhile.
    pub(super) async fn click(
        &self,
        at: Point2D,
        kind: DesktopActionKind,
        held: &[u32],
        action: &str,
        cancel: &CancellationToken,
    ) -> Result<(), DesktopError> {
        let button = HeldInput::Button(if kind == DesktopActionKind::RightClick { RIGHT_BUTTON } else { LEFT_BUTTON });
        let arrived = self.bring_pointer(at, action, cancel).await?;
        // The application has to notice the pointer first. The engine's look at the screen is part
        // of that time.
        pause(22.0 - arrived.elapsed().as_secs_f64() * 1_000.0, cancel).await?;
        self.confirm_pointer(at, cancel).await?;
        self.hold(held)?;
        self.press(button)?;
        pause(34.0, cancel).await?;
        self.release(button)?;
        if kind == DesktopActionKind::DoubleClick {
            pause(35.0, cancel).await?;
            if self.confirm_pointer(at, cancel).await.is_err() && !cancel.is_cancelled() {
                let error = format!("The pointer left {} after 1 of the presses, so the rest were not sent.", show(at));
                return Err(DesktopError::Failed(error));
            }
            self.press(button)?;
            pause(34.0, cancel).await?;
            self.release(button)?;
        }
        self.let_go(held)
    }

    fn hold(&self, keys: &[u32]) -> Result<(), DesktopError> {
        keys.iter().try_for_each(|key| self.press(HeldInput::Key(*key)))
    }

    fn let_go(&self, keys: &[u32]) -> Result<(), DesktopError> {
        keys.iter().rev().try_for_each(|key| self.release(HeldInput::Key(*key)))
    }

    pub(super) fn modifier_keys(&self, names: &[String]) -> Result<Vec<u32>, DesktopError> {
        let unknown = |name: &String| DesktopError::Failed(format!("Unknown modifier: {name}"));
        names.iter().map(|name| self.modifier_key(Modifier::parse(name).ok_or_else(|| unknown(name))?)).collect()
    }

    /// Moves the pointer for whoever has to be fast: without a path. Returns when the desktop reports it there.
    pub(crate) async fn jump(&self, to: Point2D, cancel: &CancellationToken) -> Result<(), DesktopError> {
        self.resting.send_replace(None);
        self.input.move_to(to).map_err(failed)?;
        self.land(to, cancel).await
    }

    /// A short click where the pointer is. The button goes down before this waits for anything.
    pub(crate) async fn tap(&self, cancel: &CancellationToken) -> Result<(), DesktopError> {
        let button = HeldInput::Button(LEFT_BUTTON);
        self.press(button)?;
        pause(TAP_MS, cancel).await?;
        self.release(button)
    }

    /// Gets the pointer onto `to` before input is sent, and returns when it got there. If `prepare_pointer` already brought it there
    /// for this action, the engine has checked the screen since, and moving it again would undo that.
    pub(super) async fn bring_pointer(
        &self,
        to: Point2D,
        action: &str,
        cancel: &CancellationToken,
    ) -> Result<Instant, DesktopError> {
        let prepared = self.prepared().take();
        match prepared {
            Some((id, place, arrived)) if id == action && PointerGlide::has_arrived(place, to) => {
                self.confirm_pointer(to, cancel).await?;
                Ok(arrived)
            }
            _ => {
                self.glide(to, cancel).await?;
                Ok(Instant::now())
            }
        }
    }

    /// Moves the pointer along a natural path and returns when the desktop reports it there.
    pub(super) async fn glide(&self, to: Point2D, cancel: &CancellationToken) -> Result<(), DesktopError> {
        self.resting.send_replace(None);
        let from = self.pointer.borrow().map_or(to, |place| place.at);
        let screens: Vec<Rect2D> = self.windows.desktop().borrow().screens.iter().map(|screen| screen.bounds).collect();
        let glide = PointerGlide::new(from, to, &screens, *self.reduced_motion.borrow());
        let start = Instant::now();
        loop {
            if cancel.is_cancelled() {
                return Err(DesktopError::Cancelled);
            }
            let elapsed = start.elapsed().as_secs_f64();
            self.input.move_to(glide.position(elapsed)).map_err(failed)?;
            if glide.is_finished(elapsed) {
                break;
            }
            tokio::time::sleep(GLIDE_INTERVAL).await;
        }
        self.land(to, cancel).await
    }

    /// Returns when the desktop reports the pointer on `to`, where it was just sent.
    async fn land(&self, to: Point2D, cancel: &CancellationToken) -> Result<(), DesktopError> {
        if self.confirm_pointer(to, cancel).await.is_err() {
            self.input.move_to(to).map_err(failed)?;
            self.confirm_pointer(to, cancel).await?;
        }
        self.rest(to);
        Ok(())
    }

    /// Waits until the desktop reports the pointer on `at`.
    pub(super) async fn confirm_pointer(&self, at: Point2D, cancel: &CancellationToken) -> Result<(), DesktopError> {
        let mut pointer = self.pointer.clone();
        let arrived = pointer.wait_for(|place| place.is_some_and(|place| PointerGlide::has_arrived(place.at, at)));
        tokio::select! {
            biased;
            () = cancel.cancelled() => Err(DesktopError::Cancelled),
            arrived = tokio::time::timeout(ARRIVAL_LIMIT, arrived) => match arrived {
                Ok(Ok(_)) => Ok(()),
                _ => Err(DesktopError::Failed(format!("The pointer did not reach {}, so nothing was pressed.", show(at)))),
            },
        }
    }

    pub(super) async fn scroll(
        &self,
        x: f64,
        y: f64,
        modifiers: &[String],
        cancel: &CancellationToken,
    ) -> Result<(), DesktopError> {
        let distance = x.abs().max(y.abs());
        // With a modifier a scroll is a zoom, which needs smaller steps, all alike.
        let is_zoom = !modifiers.is_empty();
        let steps = if is_zoom { (distance / 20.0).clamp(6.0, 12.0) } else { (distance / 50.0).clamp(1.0, 12.0) }.floor();
        // It starts and ends gently. Whole points, which some systems round to, add up to all of the way.
        let after = |step: usize, whole: f64| {
            let part = step as f64 / steps;
            if is_zoom { whole * part } else { (whole * part * part * (3.0 - 2.0 * part)).round() }
        };
        let held = self.modifier_keys(modifiers)?;
        self.hold(&held)?;
        for step in 0..steps as usize {
            if step > 0 {
                pause(16.0, cancel).await?;
            }
            trace::mark(Stage::InputDispatched);
            let part = |whole: f64| after(step + 1, whole) - after(step, whole);
            self.input.scroll(part(x), part(y)).map_err(failed)?;
        }
        self.let_go(&held)
    }

    fn modifier_key(&self, modifier: Modifier) -> Result<u32, DesktopError> {
        // Any key has the modifier in front of it; space is on every layout.
        let chord = KeyChord { key: "space".into(), modifiers: [modifier].into() };
        let keys =
            self.input.keys(&chord).ok_or_else(|| DesktopError::Failed("The keyboard layout lacks that modifier".into()))?;
        Ok(keys[0])
    }
}
