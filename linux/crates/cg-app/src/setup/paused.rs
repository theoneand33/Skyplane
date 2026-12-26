//! The applications that the user keeps Skyplane out of.

use super::{Message, Setup};
use cg_desktop::paused::PausedApp;
use cg_ui::setup::App;

impl Setup {
    /// Finds out which applications there are to choose from.
    pub(super) fn find_apps(&self) {
        let (installed, messages) = (self.parts.installed.clone(), self.messages.clone());
        tokio::task::spawn_blocking(move || {
            let _ = messages.send(Message::Installed(installed()));
        });
    }

    pub(super) fn list_apps(&mut self) {
        let paused = self.parts.settings.get().paused_apps;
        let is_paused = |id: &str| paused.iter().any(|app| app.id == id);
        let others = self.installed.iter().filter(|app| !is_paused(&app.id));
        self.view.apps = others.map(|app| App { id: app.id.clone(), name: app.name().to_owned() }).collect();
        self.view.apps.sort_by_cached_key(|app| app.name.to_lowercase());
        self.view.paused_apps = paused.into_iter().map(|app| App { id: app.id, name: app.name }).collect();
    }

    pub(super) fn pause_app(&mut self, id: &str) {
        let Some(app) = self.installed.iter().find(|app| app.id == id).map(PausedApp::from) else { return };
        self.change_paused(|paused| {
            paused.retain(|paused| paused.id != app.id);
            paused.push(app);
        });
    }

    pub(super) fn resume_app(&mut self, id: &str) {
        self.change_paused(|paused| paused.retain(|app| app.id != id));
    }

    fn change_paused(&mut self, change: impl FnOnce(&mut Vec<PausedApp>)) {
        self.parts.settings.change(|settings| change(&mut settings.paused_apps));
        self.parts.paused.send_replace(self.parts.settings.get().paused_apps);
        self.list_apps();
    }
}
