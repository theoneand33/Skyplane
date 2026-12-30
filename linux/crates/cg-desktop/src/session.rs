//! The desktop, for as long as the user shares it with Skyplane.

use crate::accessibility::Inspector;
use crate::apps::Programs;
use crate::capture::{Capture, Screen};
use crate::downloads;
use crate::executor::{Executor, LateReturn};
pub use crate::grant::Grant;
use crate::input::Input;
use crate::media::Media;
use crate::paused::PausedApps;
use crate::scripts;
use crate::windows::{Pointer, Windows};
use async_trait::async_trait;
use cg_core::desktop_control::DesktopControl;
use cg_core::models::{ActionOutcome, DesktopAction, DesktopActionKind, Point2D, ScreenFrame};
use cg_core::ports::{
    CaptureError, DesktopError, DesktopExecutor, Download, Installed, Pieces, ScreenCapture, Selection, Sharing, SharingError,
    SharingEvent, WayBack,
};
use cg_core::trace::{self, Stage};
use std::sync::{Arc, Mutex, PoisonError};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

/// Asks the user to share the desktop.
#[async_trait]
pub trait Gate: Send + Sync {
    async fn open(&self) -> Result<Access, SharingError>;
}

/// What the user's consent opens.
pub struct Access {
    pub windows: Arc<dyn Windows>,
    pub pointer: Pointer,
    pub input: Arc<dyn Input>,
    pub screen: Arc<dyn Screen>,
    pub inspector: Arc<dyn Inspector>,
    pub programs: Arc<dyn Programs>,
    /// `None` if the desktop does not let programs control what plays.
    pub media: Option<Arc<dyn Media>>,
    /// Told when the user presses a key or a button, or turns the wheel. `None` if the desktop keeps that from
    /// programs, as Wayland does.
    pub user_input: Option<Arc<Notify>>,
    pub grant: Box<dyn Grant>,
}

/// The hands and eyes of the engine. Without the user's consent every use of them fails.
pub struct SharedDesktop {
    reduced_motion: tokio::sync::watch::Receiver<bool>,
    paused: PausedApps,
    gate: Box<dyn Gate>,
    open: Mutex<Option<Arc<Open>>>,
    late: LateReturn,
}

struct Open {
    capture: Capture,
    executor: Executor,
    user_input: Option<Arc<Notify>>,
    grant: Box<dyn Grant>,
}

impl SharedDesktop {
    pub fn with_reduced_motion(mut self, reduced: tokio::sync::watch::Receiver<bool>) -> Self {
        self.reduced_motion = reduced;
        self
    }

    /// Keeps out of `paused` applications.
    pub fn new(gate: impl Gate + 'static, paused: PausedApps) -> Self {
        Self {
            reduced_motion: tokio::sync::watch::channel(false).1,
            paused,
            gate: Box::new(gate),
            open: Mutex::default(),
            late: LateReturn::default(),
        }
    }

    fn open(&self) -> Option<Arc<Open>> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn replace(&self, open: Option<Open>) -> Option<Arc<Open>> {
        std::mem::replace(&mut self.open.lock().unwrap_or_else(PoisonError::into_inner), open.map(Arc::new))
    }

    fn capture(&self) -> Result<Arc<Open>, CaptureError> {
        self.open().ok_or_else(|| CaptureError("The screen is not shared with Skyplane.".into()))
    }

    fn executor(&self) -> Result<Arc<Open>, DesktopError> {
        self.open().ok_or_else(|| DesktopError::Failed("Skyplane may not use the pointer and keyboard now.".into()))
    }
}

#[async_trait]
impl Sharing for SharedDesktop {
    async fn start(&self) -> Result<(), SharingError> {
        let Access { windows, pointer, input, screen, inspector, programs, media, user_input, grant } = self.gate.open().await?;
        let capture = Capture::new(screen, windows.clone(), pointer.clone(), inspector, programs.clone(), self.paused.clone());
        let executor = Executor::new(input, windows, pointer, programs, self.paused.clone())
            .with_media(media)
            .with_reduced_motion(self.reduced_motion.clone())
            .with_late_return(self.late.clone());
        self.replace(Some(Open { capture, executor, user_input, grant }));
        Ok(())
    }

    async fn stop(&self) {
        if let Some(open) = self.replace(None) {
            open.grant.close().await;
        }
    }

    async fn event(&self) -> SharingEvent {
        let Some(open) = self.open() else { return SharingEvent::Ended };
        tokio::select! {
            () = open.grant.ended() => SharingEvent::Ended,
            () = open.executor.user_takes_over() => SharingEvent::UserTookOver,
            () = noticed(open.user_input.as_deref()) => SharingEvent::UserTookOver,
        }
    }
}

async fn noticed(user_input: Option<&Notify>) {
    match user_input {
        Some(user_input) => user_input.notified().await,
        None => std::future::pending().await,
    }
}

#[async_trait]
impl ScreenCapture for SharedDesktop {
    async fn latest_frame(&self) -> Result<ScreenFrame, CaptureError> {
        self.capture()?.capture.latest_frame().await
    }

    async fn fresh_frame(&self) -> Result<ScreenFrame, CaptureError> {
        self.capture()?.capture.fresh_frame().await
    }

    async fn selection(&self) -> Option<Selection> {
        self.open()?.capture.selection().await
    }
}

#[async_trait]
impl DesktopExecutor for SharedDesktop {
    async fn execute(
        &self,
        action: &DesktopAction,
        frame: &ScreenFrame,
        cancel: &CancellationToken,
    ) -> Result<ActionOutcome, DesktopError> {
        let open = self.executor()?;
        // The only action that also looks, so it needs both sides.
        if action.kind == DesktopActionKind::RunScript {
            return scripts::run(&open.capture, &open.executor, action, frame, cancel).await;
        }
        open.executor.execute(action, frame, cancel).await
    }

    async fn release_all_held_inputs(&self) {
        if let Some(open) = self.open() {
            open.executor.release_all_held_inputs().await;
        }
    }

    async fn installed(&self, name: &str) -> Installed {
        match self.open() {
            Some(open) => open.executor.installed(name).await,
            None => Installed::Unclear,
        }
    }

    async fn can(&self, control: DesktopControl) -> bool {
        match self.open() {
            Some(open) => open.executor.can(control).await,
            None => false,
        }
    }

    async fn downloads(&self) -> Vec<Download> {
        if self.open().is_none() {
            return Vec::new();
        }
        // The folder can be large, or on another computer.
        let read = || downloads::folder().map(|folder| downloads::read(&folder));
        tokio::task::spawn_blocking(read).await.ok().flatten().unwrap_or_default()
    }

    fn pointer(&self) -> Option<Point2D> {
        self.open()?.executor.pointer()
    }

    async fn way_back(&self, action: &DesktopAction) -> Option<WayBack> {
        self.open()?.executor.way_back(action).await
    }

    async fn go_back(&self, way: &WayBack) {
        if let Some(open) = self.open() {
            open.executor.go_back(way).await;
        }
    }

    async fn prepare_pointer(
        &self,
        action: &DesktopAction,
        frame: &ScreenFrame,
        cancel: &CancellationToken,
    ) -> Result<bool, DesktopError> {
        self.executor()?.executor.prepare_pointer(action, frame, cancel).await
    }

    async fn type_pieces(
        &self,
        pieces: Pieces,
        frame: &ScreenFrame,
        cancel: &CancellationToken,
    ) -> (usize, Result<(), DesktopError>) {
        match self.executor() {
            Ok(open) => open.executor.type_pieces(pieces, frame, cancel).await,
            Err(error) => (0, Err(error)),
        }
    }

    async fn replace_text(&self, text: &str, frame: &ScreenFrame) -> bool {
        // Only what reads the fields can reach one without the keyboard.
        let Some(open) = self.open() else { return false };
        let is_replaced = open.capture.replace_text(text, frame).await;
        if is_replaced {
            trace::mark(Stage::InputDispatched);
        }
        is_replaced
    }

    fn scrolls_short(&self) -> bool {
        self.open().is_some_and(|open| open.executor.scrolls_short())
    }

    fn left_out(&self, text: &str) -> String {
        self.open().map(|open| open.executor.left_out(text)).unwrap_or_default()
    }
}
