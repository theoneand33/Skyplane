#![allow(unsafe_code)]

use super::{Shared, failed};
use crate::accessibility::Uia;
use crate::apps::System;
use crate::capture::GraphicsCapture;
use crate::hotkeys::Wanted;
use crate::input::{Events, UserInput};
use crate::session::{Access, Gate};
use crate::windows::{WindowManager, Windows};
use async_trait::async_trait;
use cg_core::ports::SharingError;
use std::sync::Arc;
use tokio::sync::watch;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};

/// The desktop that this process runs on. Windows asks nobody for a consent, so what the user says in
/// Skyplane's own setup is all there is.
pub struct LocalDesktop {
    shortcuts: watch::Receiver<Wanted>,
}

impl LocalDesktop {
    /// The user stays in control by pressing `shortcuts`, so that alone does not count as taking over.
    pub fn new(shortcuts: watch::Receiver<Wanted>) -> Self {
        Self { shortcuts }
    }
}

#[async_trait]
impl Gate for LocalDesktop {
    async fn open(&self) -> Result<Access, SharingError> {
        // All places are in pixels then, on every screen. The interface has mostly asked for that already,
        // and then this is refused.
        // SAFETY: a constant of the system.
        let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let windows = WindowManager::connect().map_err(|error| failed("Windows does not report its windows.", &error))?;
        let user = UserInput::watch(self.shortcuts.clone()).await;
        let user = user.map_err(|error| failed("Windows does not tell where the pointer is.", &error))?;
        let inspector = Uia::connect().map_err(|error| failed("Windows does not describe its controls.", &error))?;
        let screen = GraphicsCapture::open().await.map_err(|error| failed("No picture of the screen.", &error))?;
        Ok(Access {
            pointer: user.pointer(),
            input: Arc::new(Events),
            inspector: Arc::new(inspector),
            programs: Arc::new(System::default()),
            media: None,
            user_input: Some(user.noticed()),
            grant: Box::new(Shared::new(screen.ended(), windows.desktop(), user)),
            windows: Arc::new(windows),
            screen: Arc::new(screen),
        })
    }
}
