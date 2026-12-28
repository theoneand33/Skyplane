//! What Skyplane must neither show to the model nor act on: password managers, password fields, prompts of the system,
//! and the applications that the user has paused.

use crate::accessibility::Inspector;
use crate::paused::PausedApps;
use crate::windows::{Desktop, Window, Windows, still_reports};
use cg_core::clock::monotonic_ms;
use cg_core::models::{DisplayDescriptor, Rect2D};
use cg_core::safety::apps::{AppClass, classify};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tokio::sync::watch;
use tokio::task::JoinHandle;

/// Whoever looks at the screen for the model asks this first, and again before the model gets to see it.
pub(crate) struct Guard {
    windows: Arc<dyn Windows>,
    inspector: Arc<dyn Inspector>,
    paused: PausedApps,
    front: Arc<Mutex<Front>>,
    follower: JoinHandle<()>,
}

impl Guard {
    /// Must be called within a Tokio runtime.
    pub(crate) fn new(windows: Arc<dyn Windows>, inspector: Arc<dyn Inspector>, paused: PausedApps) -> Self {
        let front = Arc::new(Mutex::new(Front::default()));
        let follower = tokio::spawn({
            let (front, mut desktop, mut paused) = (front.clone(), windows.desktop(), paused.clone());
            async move {
                loop {
                    lock(&front).notice(&desktop.borrow_and_update(), &paused);
                    tokio::select! {
                        changed = desktop.changed() => if changed.is_err() { return },
                        () = paused.changed() => {}
                    }
                }
            }
        });
        Self { windows, inspector, paused, front, follower }
    }

    pub(crate) fn desktop(&self) -> watch::Receiver<Desktop> {
        self.windows.desktop()
    }

    /// The desktop and the screen that `choose` picks there, if the model may see that now. Otherwise the reason.
    pub(crate) async fn look(
        &self,
        choose: impl FnOnce(&Desktop) -> Result<DisplayDescriptor, String> + Send,
    ) -> Result<(Desktop, DisplayDescriptor), String> {
        let reports = self.windows.desktop();
        if !still_reports(&reports) {
            return Err("The desktop no longer reports its windows. Start sharing again.".into());
        }
        let desktop = reports.borrow().clone();
        lock(&self.front).notice(&desktop, &self.paused);
        // Before anything asks the application about its fields.
        if let Some(reason) = self.paused.in_front(&desktop) {
            return Err(reason);
        }
        if desktop.front().is_some_and(is_credential_window) {
            return Err("Screen capture blocked: a password manager or a system prompt is in front.".into());
        }
        if self.inspector.password_has_focus().await {
            return Err("Screen capture blocked: a password field has the keyboard.".into());
        }
        let display = choose(&desktop)?;
        self.paused.keep_out(&desktop, display.bounds)?;
        Ok((desktop, display))
    }

    /// Only whether a paused application is there now, for what follows at once on a [`Self::look`] and cannot wait for
    /// another. It notices neither a password manager nor a password field.
    pub(crate) fn keeps_out(&self, desktop: &Desktop, screen: Rect2D) -> Result<(), String> {
        self.paused.keep_out(desktop, screen)
    }

    /// Whether the model may know that this window is open.
    pub(crate) fn may_name(&self, window: &Window) -> bool {
        !is_credential_window(window) && self.paused.owner(&window.app_id).is_none()
    }

    /// Since when the same window has been in front.
    pub(crate) fn in_front_since(&self) -> f64 {
        lock(&self.front).since
    }

    /// Until when `screen` showed something private, if it ever did. A picture from before that can show it.
    pub(crate) fn private_until(&self, screen: Rect2D) -> Option<f64> {
        lock(&self.front).private_until(screen)
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.follower.abort();
    }
}

/// Which window is in front and since when, to tell whether a picture can show an earlier one.
#[derive(Default)]
struct Front {
    window: Option<Window>,
    since: f64,
    /// As it was last noticed.
    desktop: Desktop,
    /// Until when each screen showed what no picture may, which an old one would show.
    private_until: Vec<(Rect2D, f64)>,
}

impl Front {
    fn notice(&mut self, desktop: &Desktop, paused: &PausedApps) {
        let (front, now) = (desktop.front(), monotonic_ms());
        if !is_same_window(self.window.as_ref(), front) {
            self.since = now;
            self.window = front.cloned();
        }
        let is_private = |desktop: &Desktop, screen| {
            let has_secrets = desktop.front().is_some_and(|front| is_credential_window(front) && front.may_be_on(screen));
            has_secrets || paused.seen_on(desktop, screen).is_some()
        };
        let until = |screen| {
            // By the list as it is now: an application that the user has resumed may be in an old picture.
            let has_gone = is_private(&self.desktop, screen) && !is_private(desktop, screen);
            if has_gone { now } else { self.private_until(screen).unwrap_or(0.0) }
        };
        self.private_until = desktop.screens.iter().map(|screen| (screen.bounds, until(screen.bounds))).collect();
        self.desktop = desktop.clone();
    }

    /// Until when `screen` showed something private, if it ever did.
    fn private_until(&self, screen: Rect2D) -> Option<f64> {
        let known = self.private_until.iter().find(|(known, _)| *known == screen);
        known.map(|(_, until)| *until).filter(|until| *until > 0.0)
    }
}

/// Whether it is a password manager or asks for a password. The desktop reports prompts of the system as such windows.
/// A look in the background keeps out of more: see [`cg_core::safety::apps::holds_secrets`].
pub(crate) fn is_credential_window(window: &Window) -> bool {
    classify(&window.app_id, "") == AppClass::Credentials
}

pub(crate) fn is_same_window(a: Option<&Window>, b: Option<&Window>) -> bool {
    a.map(|window| &window.id) == b.map(|window| &window.id)
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}
