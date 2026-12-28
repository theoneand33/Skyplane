//! The applications that the user keeps Skyplane out of. It neither looks at their windows nor controls them.

use crate::apps::Application;
use crate::windows::Desktop;
use cg_core::models::Rect2D;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PausedApp {
    /// As [`Application::id`].
    pub id: String,
    pub name: String,
    /// As [`Application::window_class`]. Kept here, since the application may not be found later.
    #[serde(default)]
    pub window_class: Option<String>,
}

impl From<&Application> for PausedApp {
    fn from(app: &Application) -> Self {
        Self { id: app.id.clone(), name: app.name().to_owned(), window_class: app.window_class.clone() }
    }
}

impl PausedApp {
    /// Whether `id`, of a window, an application or a media player, belongs to it. More names count than for
    /// [`Application::owns`]: many windows call themselves `slack` and not `com.slack.Slack`, and here a window
    /// that is missed is worse than one too many.
    fn owns(&self, id: &str) -> bool {
        let last_part = self.id.rsplit('.').next();
        let names = [Some(self.id.as_str()), Some(self.name.as_str()), self.window_class.as_deref(), last_part];
        !id.is_empty() && names.into_iter().flatten().any(|name| name.eq_ignore_ascii_case(id))
    }
}

/// The list as it is now. A change counts at once.
#[derive(Debug, Clone)]
pub struct PausedApps(watch::Receiver<Vec<PausedApp>>);

impl From<watch::Receiver<Vec<PausedApp>>> for PausedApps {
    fn from(apps: watch::Receiver<Vec<PausedApp>>) -> Self {
        Self(apps)
    }
}

/// None.
impl Default for PausedApps {
    fn default() -> Self {
        Self(watch::channel(Vec::new()).1)
    }
}

impl PausedApps {
    pub fn is_empty(&self) -> bool {
        self.0.borrow().is_empty()
    }

    /// The name of the paused application that `id` belongs to.
    pub fn owner(&self, id: &str) -> Option<String> {
        self.0.borrow().iter().find(|app| app.owns(id)).map(|app| app.name.clone())
    }

    /// Why Skyplane must keep out while the keys go where they go now.
    pub(crate) fn in_front(&self, desktop: &Desktop) -> Option<String> {
        let name = self.owner(&desktop.front()?.app_id)?;
        Some(format!("{name} is in front, and it is one of your paused apps"))
    }

    /// Why Skyplane must keep out of the screen with these bounds.
    fn on_screen(&self, desktop: &Desktop, screen: Rect2D) -> Option<String> {
        self.in_front(desktop).or_else(|| {
            let name = self.seen_on(desktop, screen)?;
            Some(format!("{name} is open on this screen, and it is one of your paused apps. Minimize it"))
        })
    }

    /// Fails with the reason if Skyplane must keep out of the screen with these bounds.
    pub fn keep_out(&self, desktop: &Desktop, screen: Rect2D) -> Result<(), String> {
        self.on_screen(desktop, screen).map_or(Ok(()), Err)
    }

    /// The name of a paused application that a picture of this screen can show.
    pub(crate) fn seen_on(&self, desktop: &Desktop, screen: Rect2D) -> Option<String> {
        let mut seen = desktop.windows.iter().filter(|window| window.may_be_on(screen));
        seen.find_map(|window| self.owner(&window.app_id))
    }

    /// Returns when the list changes.
    pub(crate) async fn changed(&mut self) {
        if self.0.changed().await.is_err() {
            // Nobody can change it any more.
            std::future::pending().await
        }
    }
}
