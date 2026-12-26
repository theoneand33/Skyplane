//! Undoes that something was opened: the window that was in front comes back there.

use super::{Executor, FOCUS_LIMIT, LAUNCH_LIMIT, is_address, named};
use crate::apps::Application;
use crate::paused::PausedApps;
use crate::windows::{Desktop, Window, Windows, still_reports};
use cg_core::models::DesktopAction;
use cg_core::ports::WayBack;
use std::sync::{Arc, Mutex, PoisonError};
use tokio::time::{Instant, timeout, timeout_at};
use tokio_util::sync::{CancellationToken, DropGuard};

/// The wait for a window that is no longer wanted and may still take the front. It outlasts the executor,
/// since the user can stop Skyplane while the program is starting, and ends when something else is opened.
#[derive(Clone, Default)]
pub struct LateReturn(Arc<Mutex<Option<DropGuard>>>);

impl LateReturn {
    pub(super) fn give_up(&self) {
        self.replace(None);
    }

    fn begin(&self, wait: impl Future<Output = ()> + Send + 'static) {
        let cancel = CancellationToken::new();
        self.replace(Some(cancel.clone().drop_guard()));
        tokio::spawn(async move {
            tokio::select! {
                // First, since the window that ends the wait may be the one that the user asked for next.
                biased;
                () = cancel.cancelled() => {}
                () = wait => {}
            }
        });
    }

    fn replace(&self, wait: Option<DropGuard>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = wait;
    }
}

/// Who has the front, for someone who wants to go back from an application to a window.
#[derive(PartialEq)]
enum Front {
    /// The window itself. Nobody has it while the desktop changes from one to another.
    Before,
    Opened,
    /// The user went there.
    Elsewhere,
}

impl Executor {
    pub(super) async fn way_back_from(&self, action: &DesktopAction) -> Option<WayBack> {
        let opened = named(action).ok()?;
        let app = self.opens_in(opened).await?;
        let desktop = self.windows.desktop();
        if !still_reports(&desktop) {
            return None;
        }
        let front = desktop.borrow().front()?.clone();
        // A website would take the place of the page that the user is looking at, in the same window. And an
        // application that is in front already has nothing to come back from.
        let is_in_front = app.owns(&front.app_id);
        (!is_in_front && !self.windows.is_backdrop(&front)).then(|| WayBack { window: front.id, opened: opened.to_owned() })
    }

    pub(super) async fn return_to(&self, way: &WayBack) {
        let Some(app) = self.opens_in(&way.opened).await else { return };
        let now = self.windows.desktop().borrow().clone();
        let Some(before) = now.windows.iter().find(|window| window.id == way.window).cloned() else { return };
        match front(&now, &before, &app) {
            Front::Opened => bring_back(&*self.windows, &before, &self.paused).await,
            // It may be on its way.
            Front::Before => {
                self.late.begin(bring_back_later(self.windows.clone(), before, app, self.paused.clone()));
            }
            Front::Elsewhere => {}
        }
    }

    /// The application that shows what is called `name`.
    async fn opens_in(&self, name: &str) -> Option<Application> {
        if is_address(name) { self.programs.browser().await } else { self.programs.find(name).await }
    }
}

fn front(desktop: &Desktop, before: &Window, app: &Application) -> Front {
    match desktop.front() {
        Some(front) if front.id != before.id => {
            if app.owns(&front.app_id) {
                Front::Opened
            } else {
                Front::Elsewhere
            }
        }
        _ => Front::Before,
    }
}

/// A paused window stays where it is.
async fn bring_back(windows: &dyn Windows, before: &Window, paused: &PausedApps) {
    if paused.owner(&before.app_id).is_some() {
        return;
    }
    let mut desktop = windows.desktop();
    windows.activate(before).await;
    let is_back = desktop.wait_for(|desktop| desktop.front.as_ref() == Some(&before.id));
    let _ = timeout(FOCUS_LIMIT, is_back).await;
}

/// Waits for `app` to take the front, which a program that was just started does only later, and takes it
/// back once. From when it has a window it gets no longer than one that was running.
async fn bring_back_later(windows: Arc<dyn Windows>, before: Window, app: Application, paused: PausedApps) {
    let mut desktop = windows.desktop();
    let mut deadline = Instant::now() + LAUNCH_LIMIT;
    loop {
        let now = desktop.borrow_and_update().clone();
        match front(&now, &before, &app) {
            Front::Opened => return bring_back(&*windows, &before, &paused).await,
            Front::Elsewhere => return,
            Front::Before => {}
        }
        if now.windows.iter().any(|window| window.id != before.id && app.owns(&window.app_id)) {
            deadline = deadline.min(Instant::now() + FOCUS_LIMIT);
        }
        if !matches!(timeout_at(deadline, desktop.changed()).await, Ok(Ok(()))) {
            return;
        }
    }
}
