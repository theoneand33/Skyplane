use crate::input::UserInput;
use crate::session::Grant;
use crate::windows::{Desktop, Screen};
use async_trait::async_trait;
use cg_core::ports::SharingError;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

/// A desktop that is shared until its screens change, the system ends the pictures of them, or nobody
/// needs it any more.
pub struct Shared {
    ended: CancellationToken,
    closed: CancellationToken,
    desktop: watch::Receiver<Desktop>,
    /// The pictures are of these, the ones that were there at the start.
    screens: Vec<Screen>,
    _user: UserInput,
}

impl Shared {
    pub fn new(ended: CancellationToken, desktop: watch::Receiver<Desktop>, user: UserInput) -> Self {
        let screens = desktop.borrow().screens.clone();
        Self { ended, closed: CancellationToken::new(), desktop, screens, _user: user }
    }
}

#[async_trait]
impl Grant for Shared {
    async fn ended(&self) {
        let mut desktop = self.desktop.clone();
        tokio::select! {
            () = self.ended.cancelled() => {}
            () = self.closed.cancelled() => {}
            _ = desktop.wait_for(|desktop| desktop.screens != self.screens) => {}
        }
    }

    async fn close(&self) {
        self.closed.cancel();
    }
}

/// The user can do nothing with the system's own words.
pub fn failed(what: &str, error: &dyn std::fmt::Display) -> SharingError {
    eprintln!("{what} {error}");
    SharingError(what.to_owned())
}
