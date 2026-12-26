//! The open windows as a task bar sees them, by the order of their use.

use super::{Desktop, Screen, Window, publish};
use crate::portal::APP_ID;
use cg_core::models::Rect2D;
use tokio::sync::watch;

/// `H` is the compositor's object for a window.
pub struct Tasks<H> {
    /// The one that was used last is the last one.
    list: Vec<Task<H>>,
    /// How many there have been. The compositor uses its own numbers again.
    count: u64,
    desktop: watch::Sender<Desktop>,
    handles: watch::Sender<Vec<(String, H)>>,
}

pub struct Task<H> {
    id: String,
    pub handle: H,
    pub app_id: String,
    pub title: String,
    pub content: Option<Rect2D>,
    pub is_minimized: bool,
    pub is_active: bool,
    /// Whether the compositor has finished its first description.
    pub is_known: bool,
}

/// What [`Tasks`] reports.
pub struct Reports<H> {
    pub desktop: watch::Receiver<Desktop>,
    /// By the ids in the desktop report.
    handles: watch::Receiver<Vec<(String, H)>>,
}

impl<H: Clone> Reports<H> {
    pub fn handle(&self, window: &Window) -> Option<H> {
        self.handles.borrow().iter().find(|(id, _)| *id == window.id).map(|(_, handle)| handle.clone())
    }
}

impl<H: Clone + PartialEq> Tasks<H> {
    pub fn new() -> (Self, Reports<H>) {
        let (desktop, desktops) = watch::channel(Desktop::default());
        let (handles, all_handles) = watch::channel(Vec::new());
        (Self { list: Vec::new(), count: 0, desktop, handles }, Reports { desktop: desktops, handles: all_handles })
    }

    pub fn add(&mut self, handle: H) {
        self.count += 1;
        self.list.push(Task {
            id: self.count.to_string(),
            handle,
            app_id: String::new(),
            title: String::new(),
            content: None,
            is_minimized: false,
            is_active: false,
            is_known: false,
        });
    }

    pub fn find(&mut self, is_wanted: impl Fn(&H) -> bool) -> Option<&mut Task<H>> {
        self.list.iter_mut().find(|task| is_wanted(&task.handle))
    }

    pub fn remove(&mut self, is_unwanted: impl Fn(&H) -> bool) {
        self.list.retain(|task| !is_unwanted(&task.handle));
    }

    pub fn report(&mut self, screens: Vec<Screen>) {
        // Stable, so the others keep their order.
        self.list.sort_by_key(|task| task.is_active);
        // Skyplane's own settings can be a window.
        let shown = || self.list.iter().filter(|task| task.is_known && task.app_id != APP_ID);
        let describe = |task: &Task<H>| Window {
            id: task.id.clone(),
            app_id: task.app_id.clone(),
            title: task.title.clone(),
            pid: None,
            content: task.content,
            is_minimized: false,
        };
        let desktop = Desktop {
            screens,
            windows: shown().filter(|task| !task.is_minimized).map(describe).collect(),
            hides_stacking: true,
            front: shown().find(|task| task.is_active).map(|task| task.id.clone()),
        };
        self.handles.send_replace(shown().map(|task| (task.id.clone(), task.handle.clone())).collect());
        publish(&self.desktop, desktop);
    }
}
