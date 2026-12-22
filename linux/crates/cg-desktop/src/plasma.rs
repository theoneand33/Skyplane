//! Opens the real desktop: KDE Plasma 6 on Wayland.

use crate::accessibility::AtSpi;
use crate::apps::System;
use crate::capture::PipeWire;
use crate::input::Libei;
use crate::portal::RemoteSession;
use crate::session::{Access, Gate, Grant};
use crate::windows::{self, KWin};
use async_trait::async_trait;
use cg_core::ports::SharingError;
use std::sync::{Arc, Mutex, PoisonError};
use tokio::sync::OnceCell;

/// Gives the keyboard back to the window the user was in before Cloudglide's own.
pub async fn return_focus() -> zbus::Result<()> {
    windows::return_focus(&zbus::Connection::session().await?).await
}

pub struct Plasma {
    /// Lasts as long as the program: KWin runs one copy of the script that reports windows.
    windows: Arc<OnceCell<Arc<KWin>>>,
    restore_token: Mutex<Option<String>>,
    remember: Box<dyn Fn(&str) + Send + Sync>,
}

impl Plasma {
    /// With the `restore_token` of an earlier session the desktop does not ask again. Each one works
    /// once; `remember` gets the next.
    pub fn new(restore_token: Option<String>, remember: impl Fn(&str) + Send + Sync + 'static) -> Self {
        Self { windows: Arc::default(), restore_token: Mutex::new(restore_token), remember: Box::new(remember) }
    }

    /// For taking the script out of KWin when the program ends.
    pub fn closer(&self) -> impl Future<Output = ()> + Send + use<> {
        let windows = self.windows.clone();
        async move {
            if let Some(windows) = windows.get() {
                windows.disconnect().await;
            }
        }
    }

    async fn windows(&self) -> zbus::Result<Arc<KWin>> {
        let connect = async || Ok(Arc::new(KWin::connect(zbus::Connection::session().await?).await?));
        self.windows.get_or_try_init(connect).await.cloned()
    }
}

#[async_trait]
impl Gate for Plasma {
    async fn open(&self) -> Result<Access, SharingError> {
        let failed = |what: &str, error: &dyn std::fmt::Display| {
            // The user can do nothing with the desktop's own words.
            eprintln!("{what} {error}");
            SharingError(what.to_owned())
        };
        // First what needs no answer from the user.
        let windows =
            self.windows().await.map_err(|error| failed("Cloudglide needs KDE Plasma 6 to use the desktop.", &error))?;
        let inspector = AtSpi::connect().await.map_err(|error| failed("Accessibility is not available.", &error))?;
        let token = self.restore_token.lock().unwrap_or_else(PoisonError::into_inner).take();
        let session = RemoteSession::request(token.as_deref()).await.map_err(|error| SharingError(error.to_string()))?;
        if let Some(token) = session.restore_token {
            (self.remember)(&token);
            *self.restore_token.lock().unwrap_or_else(PoisonError::into_inner) = Some(token);
        }
        let opened = async {
            let screen =
                PipeWire::open(session.screen, &session.screens).map_err(|error| failed("No picture of the screen.", &error))?;
            let input = Libei::connect(session.input).await.map_err(|error| SharingError(error.0))?;
            Ok((screen, input))
        };
        let (screen, input) = match opened.await {
            Ok(opened) => opened,
            Err(error) => {
                session.handle.close().await;
                return Err(error);
            }
        };
        Ok(Access {
            windows,
            input: Arc::new(input),
            screen: Arc::new(screen),
            inspector: Arc::new(inspector),
            programs: Arc::new(System::default()),
            grant: Box::new(session.handle),
        })
    }
}
