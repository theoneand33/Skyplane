//! Runs short Luau scripts that the model writes, for what has to be quicker than the model: a reaction game, or
//! something that shows for a moment only.
//!
//! A script has two sides, and only messages go between them:
//!
//! - The [`sandbox`] runs it on a thread of its own. There it can calculate, and [`Ask`]. No file, program or
//!   network is within its reach.
//! - The [`hands`] answer. They look at the screen and click, after the same checks as for any other click. They
//!   belong to the running action: once that ends, for whatever reason, the script has no hands any more.
//!
//! What the model can use is described to it in `cg-providers`, `prompt/scripts.md`.

mod hands;
mod sandbox;
mod sight;

use crate::capture::Capture;
use crate::executor::Executor;
use cg_core::clock::monotonic_ms;
use cg_core::models::{ActionOutcome, DesktopAction, Point2D, ScreenFrame};
use cg_core::ports::DesktopError;
use hands::{Ground, Hands, NO_PLACE};
use sandbox::Script;
use sight::{Area, Color, Target};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

const DEFAULT_LIMIT_MS: i64 = 30_000;
const MAX_LIMIT_MS: i64 = 120_000;
/// Clicks and key presses of one script.
const MAX_INPUTS: usize = 1_000;

/// What a script may ask for. Places are pixels of the picture that the model saw.
enum Ask {
    Color(Point2D, Reply<String>),
    WaitForColor { at: Point2D, wanted: Color, limit: Option<Duration>, reply: Reply<bool> },
    WaitForChange { area: Area, tolerance: u8, limit: Option<Duration>, reply: Reply<bool> },
    Find { wanted: Color, area: Option<Area>, limit: Duration, is_moving: bool, reply: Reply<Option<Sighting>> },
    Click(Sighting, Reply<()>),
    Press { key: String, hold: Duration, reply: Reply<()> },
    Wait(Duration, Reply<()>),
}

/// An error is what the script did wrong.
type Reply<T> = oneshot::Sender<Result<T, String>>;

/// Something seen on the screen, or only a place on it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Sighting {
    target: Target,
    /// Pixels in a second.
    velocity: Point2D,
    /// On [`monotonic_ms`].
    seen_at: f64,
}

/// How a script came to its end.
enum End {
    Finished,
    /// The script itself is at fault.
    Broken(String),
    TimeUp,
    /// It used up its clicks and key presses.
    InputsUp,
    /// It may not go on, for a reason that stops any click.
    Stopped(String),
    Failed(DesktopError),
}

/// Runs the script of `action` until it ends, or has to.
pub(crate) async fn run(
    capture: &Capture,
    executor: &Executor,
    action: &DesktopAction,
    frame: &ScreenFrame,
    cancel: &CancellationToken,
) -> Result<ActionOutcome, DesktopError> {
    let source = action.text.clone().filter(|source| !source.trim().is_empty());
    let source = source.ok_or_else(|| DesktopError::Failed("runScript needs its source as text".into()))?;
    let limit_ms = action.duration_ms.unwrap_or(DEFAULT_LIMIT_MS).clamp(1, MAX_LIMIT_MS);
    // This does not change with another look, so the model must not wait for one.
    if capture.windows.desktop().borrow().front().is_some_and(|front| front.content.is_none()) {
        return Ok(ActionOutcome { safe_to_replan: true, ..ActionOutcome::failure(action, NO_PLACE) });
    }
    let ground = match Ground::new(capture, frame).await {
        Ok(ground) => ground,
        Err(reason) => return Ok(ActionOutcome::stale(action, format!("The script was not started: {reason}"))),
    };
    let started = monotonic_ms();
    let (asks, inbox) = mpsc::unbounded_channel();
    let mut script = Script::start(source, asks).map_err(|error| DesktopError::Failed(error.to_string()))?;
    let mut hands = Hands::new(&ground, executor, cancel);
    let end = tokio::select! {
        biased;
        () = cancel.cancelled() => End::Failed(DesktopError::Cancelled),
        () = tokio::time::sleep(Duration::from_millis(limit_ms.unsigned_abs())) => End::TimeUp,
        reason = ground.lost() => End::Stopped(reason),
        end = hands.answer(inbox) => end,
        end = script.end() => match end {
            Ok(()) => End::Finished,
            Err(error) => End::Broken(error),
        },
    };
    let (inputs, said) = (hands.inputs(), script.said());
    // The click that was under way may have been cut short.
    executor.release_all();

    let took_ms = monotonic_ms() - started;
    let mut so_far = format!("after {:.1} s and {inputs} clicks and key presses", took_ms / 1_000.0);
    if !said.is_empty() {
        so_far += &format!(". It printed: {said}");
    }
    let failure = |detail: String| ActionOutcome { safe_to_replan: true, ..ActionOutcome::failure(action, detail) };
    let outcome = match end {
        End::Finished => ActionOutcome::success(action, format!("The script ended {so_far}")),
        End::TimeUp => ActionOutcome::success(action, format!("The script reached its time limit {so_far}")),
        End::InputsUp => ActionOutcome::success(action, format!("The script used up its clicks and key presses {so_far}")),
        End::Broken(error) => failure(format!("The script has an error: {error}. It ended {so_far}")),
        End::Stopped(reason) => failure(format!("The script was stopped: {reason} It ended {so_far}")),
        End::Failed(error) => return Err(error),
    };
    Ok(outcome.took(took_ms))
}
