//! Typing before the usual pause is over, as long as the field that was meant has the keyboard.
//!
//! An application can move the keyboard a moment after a key press. The pause covers that where there is one. A text that
//! starts sooner asks before each letter instead, until the pause would have ended, and stops when the keyboard is
//! elsewhere. What was typed until then stays.

use super::early::only_typed;
use super::perform::Performed;
use super::{Shared, join};
use crate::clock::monotonic_ms;
use crate::models::{ActionOutcome, DesktopAction, ScreenFrame};
use crate::ports::{DesktopError, Pieces};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

const MOVED: &str = "the keyboard went elsewhere, or the field no longer told that it has it";

/// How far a text got.
pub(super) struct Typed {
    pub count: usize,
    pub end: Result<(), DesktopError>,
    /// Why it stopped, if the field lost the keyboard.
    pub lost: Option<&'static str>,
}

impl Shared {
    /// Types `pieces` into the field that has the keyboard on `on`, and until `watched_until_ms` asks before each letter
    /// whether it still does.
    pub(super) async fn type_watched(
        &self,
        mut pieces: Pieces,
        on: &ScreenFrame,
        watched_until_ms: Option<f64>,
        cancel: &CancellationToken,
    ) -> Typed {
        let mut count = 0;
        let is_watched = || watched_until_ms.is_some_and(|until| monotonic_ms() < until);
        while is_watched() {
            let Some(piece) = cancel.run_until_cancelled(pieces.recv()).await else {
                return Typed { count, end: Err(DesktopError::Cancelled), lost: None };
            };
            let Some(piece) = piece else { return Typed { count, end: Ok(()), lost: None } };
            let piece = piece.replace("\r\n", "\n");
            let mut rest = piece.as_str();
            while let Some(letter) = rest.chars().next() {
                let next = if is_watched() { &rest[..letter.len_utf8()] } else { rest };
                // Also before what is typed in one go.
                if !self.screen.selection().await.is_some_and(|now| join::has_keys(on, &now)) {
                    return Typed { count, end: Ok(()), lost: Some(MOVED) };
                }
                let (typed, end) = self.desktop.type_pieces(only(next), on, cancel).await;
                count += typed;
                if end.is_err() {
                    return Typed { count, end, lost: None };
                }
                rest = &rest[next.len()..];
            }
        }
        let (typed, end) = self.desktop.type_pieces(pieces, on, cancel).await;
        Typed { count: count + typed, end, lost: None }
    }

    /// Carries out `typing` in this way.
    pub(super) async fn perform_watched(
        &self,
        typing: &DesktopAction,
        on: &ScreenFrame,
        watched_until_ms: f64,
        cancel: &CancellationToken,
    ) -> Performed {
        let started = monotonic_ms();
        // As the executor counts them.
        let text = typing.text.as_deref().unwrap_or_default().replace("\r\n", "\n");
        let Typed { count, end, lost } = self.type_watched(only(&text), on, Some(watched_until_ms), cancel).await;
        let outcome = match (end, lost) {
            (Ok(()), None) => ActionOutcome::success(typing, self.typed(typing)),
            (Ok(()), Some(reason)) => {
                let so_far: String = text.chars().take(count).collect();
                let stale = ActionOutcome::stale(typing, reason);
                if count == 0 {
                    return stale.into();
                }
                self.log(&DesktopAction { text: Some(so_far.clone()), ..typing.clone() }, on, None);
                let outcome = only_typed(stale, &so_far).took(monotonic_ms() - started);
                return Performed { part: Some(so_far), ..outcome.into() };
            }
            (Err(DesktopError::Cancelled), _) => ActionOutcome::cancelled(typing),
            (Err(DesktopError::Failed(detail)), _) => ActionOutcome::failure(typing, detail),
        };
        outcome.took(monotonic_ms() - started).into()
    }
}

/// A text of which nothing more is to come.
fn only(text: &str) -> Pieces {
    let (sender, pieces) = mpsc::unbounded_channel();
    // The receiver is right here.
    let _ = sender.send(text.to_owned());
    pieces
}
