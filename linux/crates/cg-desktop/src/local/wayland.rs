use crate::accessibility::AtSpi;
use crate::apps::System;
use crate::capture::{PipeWire, SharedScreen};
use crate::input::{Input, Libei, VirtualInput};
use crate::media::SystemMedia;
use crate::portal::{self, Consent, Stream, Wishes};
use crate::privacy::is_credential_window;
use crate::session::{Access, Gate};
use crate::wayland::redraw;
use crate::windows::{self, Desktop, Link, Pointer, Screen};
use async_trait::async_trait;
use cg_core::models::{Point2D, Rect2D};
use cg_core::ports::SharingError;
use std::sync::{Arc, PoisonError};
use std::time::Duration;
use tokio::sync::{Mutex, watch};

/// How long a first picture may take before Skyplane makes the screen change, and how often.
const WAKE_PAUSE: Duration = Duration::from_millis(150);
const WAKE_TRIES: usize = 5;
/// How long the desktop's own dialog may take to go once the user has answered it.
const DIALOG_LIMIT: Duration = Duration::from_secs(2);

/// Gives the keyboard back to the window the user was in before Skyplane's own.
pub async fn return_focus() -> zbus::Result<()> {
    windows::return_focus(&zbus::Connection::session().await?).await
}

/// The desktop that this process runs on.
///
/// A compositor that lets programs add a pointer and a keyboard gets those of [`VirtualInput`], and
/// its portal is asked only for the screen. The RemoteDesktop portal gives [`Libei`] on the others.
/// That order counts: such a portal can also be there without one for this desktop.
pub struct LocalDesktop {
    /// Lasts as long as the program: a compositor may run one copy of what reports windows.
    link: Arc<Mutex<Option<Link>>>,
    restore_token: std::sync::Mutex<Option<String>>,
    remember: Box<dyn Fn(&str) + Send + Sync>,
}

impl LocalDesktop {
    /// With the `restore_token` of an earlier session the desktop does not ask again. Each one works
    /// once; `remember` gets the next.
    pub fn new(restore_token: Option<String>, remember: impl Fn(&str) + Send + Sync + 'static) -> Self {
        Self { link: Arc::default(), restore_token: std::sync::Mutex::new(restore_token), remember: Box::new(remember) }
    }

    /// For leaving nothing behind in the compositor when the program ends.
    pub fn closer(&self) -> impl Future<Output = ()> + Send + use<> {
        let link = self.link.clone();
        async move {
            if let Some(link) = link.lock().await.take() {
                link.windows.disconnect().await;
            }
        }
    }

    /// The link to the compositor, or a new one if the last has ended.
    async fn link(&self) -> Result<Link, windows::LinkError> {
        let mut link = self.link.lock().await;
        if let Some(link) = link.as_ref().filter(|link| windows::still_reports(&link.windows.desktop())) {
            return Ok(link.clone());
        }
        *link = None;
        Ok(link.insert(windows::connect(zbus::Connection::session().await?).await?).clone())
    }

    async fn consent(&self, wishes: Wishes) -> Result<Consent, SharingError> {
        let token = || self.restore_token.lock().unwrap_or_else(PoisonError::into_inner);
        let used = token().take();
        let consent = portal::request(wishes, used.as_deref()).await.map_err(|error| SharingError(error.to_string()))?;
        if let Some(next) = &consent.restore_token {
            (self.remember)(next);
            *token() = Some(next.clone());
        }
        Ok(consent)
    }
}

#[async_trait]
impl Gate for LocalDesktop {
    async fn open(&self) -> Result<Access, SharingError> {
        // First what needs no answer from the user.
        let link = self.link().await.map_err(|error| SharingError(error.to_string()))?;
        let inspector = AtSpi::connect().await.map_err(|error| failed("Accessibility is not available.", &error))?;
        let bus = zbus::Connection::session().await.map_err(|error| failed("There is no message bus.", &error))?;
        let devices = VirtualInput::connect().map_err(|error| SharingError(error.0))?;
        let pointer = link.pointer.clone();
        let wishes = Wishes { input: devices.is_none(), pointer: pointer.is_none() };
        let mut consent = self.consent(wishes).await?;
        let mut desktop = link.windows.desktop();
        dialog_closed(&mut desktop).await;
        let desktop = desktop.borrow().clone();
        match open(&mut consent, devices, pointer, &desktop, link.keys_first).await {
            Ok((screen, input, pointer)) => Ok(Access {
                windows: link.windows.clone(),
                pointer,
                input,
                screen: Arc::new(screen),
                inspector: Arc::new(inspector),
                programs: Arc::new(System::default()),
                media: Some(Arc::new(SystemMedia::new(bus, Duration::from_millis(500)))),
                user_input: None,
                grant: consent.grant,
            }),
            Err(error) => {
                consent.grant.close().await;
                Err(error)
            }
        }
    }
}

/// Until then no picture is allowed, as for any prompt of the system. Also waits for the first report.
pub async fn dialog_closed(desktop: &mut watch::Receiver<Desktop>) {
    let is_gone = |desktop: &Desktop| !desktop.screens.is_empty() && !desktop.front().is_some_and(is_credential_window);
    // If it stays, taking a picture says why there is none.
    let _ = tokio::time::timeout(DIALOG_LIMIT, desktop.wait_for(is_gone)).await;
}

type Opened = (PipeWire, Arc<dyn Input>, Pointer);

async fn open(
    consent: &mut Consent,
    devices: Option<VirtualInput>,
    pointer: Option<Pointer>,
    desktop: &Desktop,
    keys_first: bool,
) -> Result<Opened, SharingError> {
    let screens = placed(&consent.streams, desktop).ok_or_else(|| {
        SharingError(
            "The desktop does not tell which of the screens it shares. Use only one, or a different resolution on each.".into(),
        )
    })?;
    let remote = consent.screen.try_clone().map_err(|error| failed("No picture of the screen.", &error))?;
    let screen = PipeWire::open(remote, &screens).map_err(|error| failed("No picture of the screen.", &error))?;
    let pointer = pointer.or_else(|| consent.has_pointer.then(|| screen.pointer()));
    Ok(match (devices, consent.input.take()) {
        (Some(devices), _) => {
            wake(&screen).await;
            // The last resort. It cannot show that the user takes over with the mouse.
            let pointer = pointer.unwrap_or_else(|| devices.pointer());
            (screen, Arc::new(devices), pointer)
        }
        (None, Some(socket)) => {
            let input = Libei::connect(socket, keys_first).await.map_err(|error| SharingError(error.0))?;
            let pointer = pointer.ok_or_else(|| {
                SharingError(
                    "The desktop does not tell where the pointer is. Update its xdg-desktop-portal, then share again.".into(),
                )
            })?;
            (screen, Arc::new(input), pointer)
        }
        (None, None) => {
            return Err(SharingError(
                "The desktop gave no pointer and keyboard. Share again, and allow remote control when it asks.".into(),
            ));
        }
    })
}

/// The portal of wlroots sends a picture when a screen changes, and a still one may not for long.
async fn wake(screen: &PipeWire) {
    for _ in 0..WAKE_TRIES {
        if screen.has_pictures(WAKE_PAUSE).await {
            return;
        }
        // Without it the first picture comes with the next change on the screen.
        let _ = tokio::task::spawn_blocking(redraw::redraw).await;
    }
}

/// Which screen each stream shows. Not every portal tells, but a screen can be the only one that fits.
/// Sizes are in points or in pixels. `None` if that leaves a doubt, since a click would then go to
/// another screen than the model sees.
pub fn placed(streams: &[Stream], desktop: &Desktop) -> Option<Vec<SharedScreen>> {
    let place = |stream: &Stream| {
        if let Some(named) = desktop.screens.iter().find(|screen| screen.name.is_some() && screen.name == stream.name) {
            return Some(named.bounds);
        }
        let has_names = desktop.screens.iter().any(|screen| screen.name.is_some());
        let is_near = |a: f64, b: f64| (a - b).abs() <= 1.0;
        let is_there = |at: Point2D, bounds: Rect2D| is_near(at.x, bounds.x) && is_near(at.y, bounds.y);
        let has_size = |(width, height): (f64, f64), screen: &Screen| {
            [1.0, screen.scale].into_iter().any(|scale| {
                let (own_width, own_height) = (screen.bounds.width * scale, screen.bounds.height * scale);
                // The pixels of a turned screen can come unturned.
                (is_near(width, own_width) && is_near(height, own_height))
                    || (is_near(width, own_height) && is_near(height, own_width))
            })
        };
        let fits = |screen: &&Screen| {
            desktop.screens.len() == 1
                || (stream.position.is_none_or(|at| has_names || is_there(at, screen.bounds))
                    && stream.size.is_none_or(|size| has_size(size, screen)))
        };
        let mut fitting = desktop.screens.iter().filter(fits);
        fitting.next().filter(|_| fitting.next().is_none()).map(|screen| screen.bounds)
    };
    streams.iter().map(|stream| Some(SharedScreen { node: stream.node, bounds: place(stream)? })).collect()
}

/// The user can do nothing with the desktop's own words.
fn failed(what: &str, error: &dyn std::fmt::Display) -> SharingError {
    eprintln!("{what} {error}");
    SharingError(what.to_owned())
}
