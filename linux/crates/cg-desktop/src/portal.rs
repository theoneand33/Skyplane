//! Asks the user, once, to share the screens and to let Cloudglide use the pointer and keyboard.

use crate::capture::SharedScreen;
use crate::session::Grant;
use ashpd::desktop::PersistMode;
use ashpd::desktop::remote_desktop::{ConnectToEISOptions, DeviceType, RemoteDesktop, SelectDevicesOptions, StartOptions};
use ashpd::desktop::screencast::{CursorMode, OpenPipeWireRemoteOptions, Screencast, SelectSourcesOptions, SourceType};
use ashpd::desktop::{CreateSessionOptions, Session};
use async_trait::async_trait;
use cg_core::models::Rect2D;
use futures_util::StreamExt;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::pin::pin;

/// Cloudglide's desktop file id. Portals and KDE show its name and remember consent under it.
pub const APP_ID: &str = "dev.cloudglide.Cloudglide";

#[derive(Debug, thiserror::Error)]
pub enum PortalError {
    #[error("Cloudglide was not allowed to see the screen and use the pointer and keyboard.")]
    Refused,
    #[error("The desktop did not grant everything Cloudglide needs. Allow a screen, the pointer and the keyboard.")]
    Incomplete,
    #[error("The desktop portal failed: {0}")]
    Failed(#[from] ashpd::Error),
}

/// What the user's consent gives.
pub struct RemoteSession {
    /// For [`crate::input::Libei`].
    pub input: UnixStream,
    /// For [`crate::capture::PipeWire`].
    pub screen: OwnedFd,
    pub screens: Vec<SharedScreen>,
    /// Lets the next session start without asking. It can be used once.
    pub restore_token: Option<String>,
    pub handle: SessionHandle,
}

/// Screen and input end when it is closed or the user takes the consent back.
pub struct SessionHandle(Session<RemoteDesktop>);

/// Names Cloudglide to the portals. It must run before any other portal call of this process.
pub async fn register() -> Result<(), PortalError> {
    let id = ashpd::AppID::try_from(APP_ID)?;
    Ok(ashpd::register_host_app(id).await?)
}

impl RemoteSession {
    /// Shows the desktop's own dialog, or none if `restore_token` still holds.
    pub async fn request(restore_token: Option<&str>) -> Result<Self, PortalError> {
        let (control, cast) = (RemoteDesktop::new().await?, Screencast::new().await?);
        let session = control.create_session(CreateSessionOptions::default()).await?;
        let devices = SelectDevicesOptions::default()
            .set_devices(DeviceType::KEYBOARD | DeviceType::POINTER)
            .set_persist_mode(PersistMode::ExplicitlyRevoked)
            .set_restore_token(restore_token);
        control.select_devices(&session, devices).await?;
        let sources = SelectSourcesOptions::default()
            .set_multiple(true)
            .set_sources(SourceType::MONITOR)
            // The model finds its own marks on a screen better without the pointer over them.
            .set_cursor_mode(CursorMode::HIDDEN);
        cast.select_sources(&session, sources).await?;
        let granted = control.start(&session, None, StartOptions::default()).await?.response().map_err(|error| match error {
            ashpd::Error::Response(_) => PortalError::Refused,
            error => PortalError::Failed(error),
        })?;
        let screens: Vec<SharedScreen> = granted
            .streams()
            .iter()
            .filter_map(|stream| {
                let ((x, y), (width, height)) = (stream.position()?, stream.size()?);
                let bounds = Rect2D::new(x.into(), y.into(), width.into(), height.into());
                Some(SharedScreen { node: stream.pipe_wire_node_id(), bounds })
            })
            .collect();
        let allowed = granted.devices();
        if screens.is_empty() || !allowed.contains(DeviceType::KEYBOARD) || !allowed.contains(DeviceType::POINTER) {
            let _ = session.close().await;
            return Err(PortalError::Incomplete);
        }
        let screen = cast.open_pipe_wire_remote(&session, OpenPipeWireRemoteOptions::default()).await?;
        let input = control.connect_to_eis(&session, ConnectToEISOptions::default()).await?.into();
        Ok(Self {
            input,
            screen,
            screens,
            restore_token: granted.restore_token().map(str::to_owned),
            handle: SessionHandle(session),
        })
    }
}

#[async_trait]
impl Grant for SessionHandle {
    async fn ended(&self) {
        // Without the signal's stream there is no desktop bus any more, which ends the session too.
        if let Ok(closed) = self.0.receive_closed().await {
            pin!(closed).next().await;
        }
    }

    async fn close(&self) {
        let _ = self.0.close().await;
    }
}
