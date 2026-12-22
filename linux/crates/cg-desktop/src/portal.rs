//! Asks the user, once, to share the screens and, where that is how it is done, to let Cloudglide use
//! the pointer and keyboard.

use crate::session::Grant;
use ashpd::desktop::remote_desktop::{ConnectToEISOptions, DeviceType, RemoteDesktop, SelectDevicesOptions, StartOptions};
use ashpd::desktop::screencast::{
    CursorMode, OpenPipeWireRemoteOptions, Screencast, SelectSourcesOptions, SourceType, StartCastOptions, Streams,
};
use ashpd::desktop::{CreateSessionOptions, PersistMode, Session, SessionPortal};
use async_trait::async_trait;
use cg_core::models::Point2D;
use futures_util::StreamExt;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::pin::pin;

/// Cloudglide's desktop file id. Portals and desktops show its name and remember consent under it.
pub const APP_ID: &str = "dev.cloudglide.Cloudglide";

#[derive(Debug, thiserror::Error)]
pub enum PortalError {
    #[error("Cloudglide was not allowed to see the screen and use the pointer and keyboard.")]
    Refused,
    #[error("The desktop did not grant everything Cloudglide needs. Allow a whole screen, the pointer and the keyboard.")]
    Incomplete,
    #[error("The desktop portal failed: {0}")]
    Failed(#[from] ashpd::Error),
}

/// What to ask for besides pictures of the screens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wishes {
    /// The pointer and keyboard.
    pub input: bool,
    /// The pointer's place beside the pictures.
    pub pointer: bool,
}

/// What the user's consent gives.
pub struct Consent {
    /// For [`crate::input::Libei`]. `None` if it was not wished for.
    pub input: Option<UnixStream>,
    /// For [`crate::capture::PipeWire`].
    pub screen: OwnedFd,
    pub streams: Vec<Stream>,
    /// Whether the streams tell the pointer's place.
    pub has_pointer: bool,
    /// Lets the next session start without asking. It can be used once.
    pub restore_token: Option<String>,
    pub grant: Box<dyn Grant>,
}

/// Pictures of one screen.
#[derive(Debug, Clone, PartialEq)]
pub struct Stream {
    /// Its number in PipeWire.
    pub node: u32,
    /// The screen's first point and size in global screen points, where the portal tells them.
    pub position: Option<Point2D>,
    pub size: Option<(f64, f64)>,
    /// What the portal calls the screen. Only some use the compositor's name.
    pub name: Option<String>,
}

/// Names Cloudglide to the portals. It must run before any other portal call of this process.
pub async fn register() -> Result<(), PortalError> {
    let id = ashpd::AppID::try_from(APP_ID)?;
    Ok(ashpd::register_host_app(id).await?)
}

/// Shows the desktop's own dialog, or none if `restore_token` still holds.
pub async fn request(wishes: Wishes, restore_token: Option<&str>) -> Result<Consent, PortalError> {
    let cast = Screencast::new().await?;
    let offered = cast.available_cursor_modes().await.unwrap_or_default();
    // The model finds its own marks on a screen better without the pointer over them.
    let (metadata, hidden) = (CursorMode::METADATA, CursorMode::HIDDEN);
    let mode = [metadata, hidden].into_iter().find(|mode| offered.contains(*mode) && (*mode == hidden || wishes.pointer));
    let has_pointer = mode == Some(metadata);
    let sources = SelectSourcesOptions::default().set_multiple(true).set_sources(SourceType::MONITOR).set_cursor_mode(mode);
    if !wishes.input {
        let session = cast.create_session(CreateSessionOptions::default()).await?;
        let sources = sources.set_persist_mode(PersistMode::ExplicitlyRevoked).set_restore_token(restore_token);
        cast.select_sources(&session, sources).await?;
        let started = cast.start(&session, None, StartCastOptions::default()).await?.response();
        let granted: Streams = started.map_err(refused)?;
        let streams = streams(granted.streams());
        if streams.is_empty() {
            let _ = session.close().await;
            return Err(PortalError::Incomplete);
        }
        return Ok(Consent {
            input: None,
            screen: cast.open_pipe_wire_remote(&session, OpenPipeWireRemoteOptions::default()).await?,
            streams,
            has_pointer,
            restore_token: granted.restore_token().map(str::to_owned),
            grant: Box::new(Open(session)),
        });
    }
    let control = RemoteDesktop::new().await?;
    let session = control.create_session(CreateSessionOptions::default()).await?;
    let devices = SelectDevicesOptions::default()
        .set_devices(DeviceType::KEYBOARD | DeviceType::POINTER)
        .set_persist_mode(PersistMode::ExplicitlyRevoked)
        .set_restore_token(restore_token);
    control.select_devices(&session, devices).await?;
    cast.select_sources(&session, sources).await?;
    let granted = control.start(&session, None, StartOptions::default()).await?.response().map_err(refused)?;
    let (streams, allowed) = (streams(granted.streams()), granted.devices());
    if streams.is_empty() || !allowed.contains(DeviceType::KEYBOARD) || !allowed.contains(DeviceType::POINTER) {
        let _ = session.close().await;
        return Err(PortalError::Incomplete);
    }
    Ok(Consent {
        screen: cast.open_pipe_wire_remote(&session, OpenPipeWireRemoteOptions::default()).await?,
        input: Some(control.connect_to_eis(&session, ConnectToEISOptions::default()).await?.into()),
        streams,
        has_pointer,
        restore_token: granted.restore_token().map(str::to_owned),
        grant: Box::new(Open(session)),
    })
}

fn refused(error: ashpd::Error) -> PortalError {
    match error {
        ashpd::Error::Response(_) => PortalError::Refused,
        error => PortalError::Failed(error),
    }
}

fn streams(granted: &[ashpd::desktop::screencast::Stream]) -> Vec<Stream> {
    let describe = |stream: &ashpd::desktop::screencast::Stream| Stream {
        node: stream.pipe_wire_node_id(),
        position: stream.position().map(|(x, y)| Point2D::new(x.into(), y.into())),
        size: stream.size().map(|(width, height)| (width.into(), height.into())),
        name: stream.mapping_id().map(str::to_owned),
    };
    // Hyprland's portal offers windows and regions too, whatever it is asked for.
    let is_screen =
        |stream: &&ashpd::desktop::screencast::Stream| stream.source_type().is_none_or(|kind| kind == SourceType::MONITOR);
    granted.iter().filter(is_screen).map(describe).collect()
}

/// Screen and input end when it is closed or the user takes the consent back.
struct Open<T: SessionPortal>(Session<T>);

#[async_trait]
impl<T: SessionPortal + Send + Sync> Grant for Open<T> {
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
