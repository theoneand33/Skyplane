use super::{Desktop, publish};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;
use tokio::sync::watch;

/// How often to look for changes.
const INTERVAL: Duration = Duration::from_millis(50);

/// Reports the desktop of a system that tells nobody about its changes: it looks again and again.
pub struct Polling(Arc<Reports>);

struct Reports {
    desktop: watch::Sender<Desktop>,
    read: Box<dyn Fn() -> Desktop + Send + Sync>,
    /// Held from reading to publishing, so that nothing old follows something newer.
    turn: Mutex<()>,
}

impl Polling {
    /// Looks with `read` until dropped.
    pub fn start(read: impl Fn() -> Desktop + Send + Sync + 'static) -> std::io::Result<Self> {
        let reports = Arc::new(Reports { desktop: watch::Sender::default(), read: Box::new(read), turn: Mutex::default() });
        reports.refresh();
        let weak = Arc::downgrade(&reports);
        std::thread::Builder::new().name("windows".into()).spawn(move || {
            while let Some(reports) = Weak::upgrade(&weak) {
                reports.refresh();
                drop(reports);
                std::thread::sleep(INTERVAL);
            }
        })?;
        Ok(Self(reports))
    }

    /// The desktop as it is now, and what becomes of it.
    pub fn desktop(&self) -> watch::Receiver<Desktop> {
        self.0.refresh();
        self.0.desktop.subscribe()
    }
}

impl Reports {
    fn refresh(&self) {
        let _turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        publish(&self.desktop, (self.read)());
    }
}
