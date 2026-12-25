use super::{Executor, FOCUS_LIMIT};
use crate::media::MediaError;
use cg_core::desktop_control::{DesktopControl, WindowChange};
use cg_core::models::{ActionOutcome, DesktopAction, ScreenFrame};
use cg_core::ports::DesktopError;
use cg_core::trace::{self, Stage};
use tokio_util::sync::CancellationToken;

impl Executor {
    pub(super) async fn can_control(&self, control: DesktopControl) -> bool {
        match control {
            DesktopControl::Media(control) => match &self.media {
                Some(media) => media.can(control).await,
                None => false,
            },
            DesktopControl::Window(change) => {
                let desktop = self.windows.desktop();
                let has_window = desktop.borrow().front().is_some_and(|window| !self.windows.is_backdrop(window));
                has_window && self.windows.can(change)
            }
        }
    }

    /// Asks the desktop itself. If that fails and nothing can have changed, the model may look for another way.
    pub(super) async fn control(
        &self,
        action: &DesktopAction,
        frame: &ScreenFrame,
        cancel: &CancellationToken,
    ) -> Result<ActionOutcome, DesktopError> {
        let control = action.control.ok_or_else(|| DesktopError::Failed("control needs what to change".into()))?;
        trace::mark(Stage::InputDispatched);
        let done = match (control, &self.media) {
            (DesktopControl::Media(control), Some(media)) => match media.control(control).await {
                Err(MediaError::Unclear(detail)) => return Ok(ActionOutcome::failure(action, detail)),
                done => done.map_err(|error| error.to_string()),
            },
            (DesktopControl::Media(_), None) => Err("This desktop does not tell what plays".into()),
            (DesktopControl::Window(change), _) => self.change_window(change, frame, cancel).await?,
        };
        Ok(match done {
            Ok(detail) => ActionOutcome::success(action, detail),
            Err(detail) => ActionOutcome { safe_to_replan: true, ..ActionOutcome::failure(action, detail) },
        })
    }

    /// Changes the window that was in front on `frame`, and waits until the desktop reports it.
    async fn change_window(
        &self,
        change: WindowChange,
        frame: &ScreenFrame,
        cancel: &CancellationToken,
    ) -> Result<Result<String, String>, DesktopError> {
        let mut desktop = self.windows.desktop();
        let seen = frame.ground.as_ref().map(|ground| &ground.window);
        let front = desktop.borrow_and_update().front().filter(|window| Some(&window.id) == seen).cloned();
        let Some(window) = front else { return Ok(Err("Another window is in front now. Nothing was changed".into())) };
        // Hyprland moves the pointer to the window that comes to the front, also once a window has closed itself.
        // That is not the user's hand.
        self.resting.send_replace(None);
        self.windows.change(&window, change).await;
        let changed = desktop.wait_for(|desktop| {
            let now = desktop.windows.iter().find(|now| now.id == window.id);
            match change {
                WindowChange::Close | WindowChange::Minimize => now.is_none(),
                WindowChange::Maximize | WindowChange::Restore => now.is_some_and(|now| now.content != window.content),
            }
        });
        let in_time = tokio::select! {
            () = cancel.cancelled() => return Err(DesktopError::Cancelled),
            changed = tokio::time::timeout(FOCUS_LIMIT, changed) => matches!(changed, Ok(Ok(_))),
        };
        let title = &window.title;
        Ok(match (change, in_time) {
            (WindowChange::Maximize, true) => Ok(format!("Maximized \"{title}\"")),
            (WindowChange::Restore, true) => Ok(format!("Restored the size of \"{title}\"")),
            (WindowChange::Minimize, true) => Ok(format!("Minimized \"{title}\"")),
            (WindowChange::Close, true) => Ok(format!("Closed \"{title}\"")),
            (WindowChange::Close, false) => {
                Err(format!("\"{title}\" was asked to close and is still open. It may ask about unsaved changes first"))
            }
            (_, false) => Err(format!("\"{title}\" looks the same as before. It may have been like this already")),
        })
    }
}
