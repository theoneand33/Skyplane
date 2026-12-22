#![allow(unsafe_code)]

use crate::accessibility::Ax;
use crate::apps::System;
use crate::capture::ScreenCaptureKit;
use crate::input::{Events, UserInput};
use crate::session::{Access, Gate, Grant};
use crate::windows::{Desktop, Screen, WindowServer, Windows, follow_pointer};
use async_trait::async_trait;
use cg_core::ports::SharingError;
use objc2_application_services::{AXIsProcessTrustedWithOptions, kAXTrustedCheckOptionPrompt};
use objc2_core_foundation::{CFBoolean, CFDictionary};
use objc2_core_graphics::{CGPreflightScreenCaptureAccess, CGRequestScreenCaptureAccess};
use std::sync::Arc;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

/// The desktop that this process runs on. The user's consent is what the system settings allow.
#[derive(Default)]
pub struct LocalDesktop;

#[async_trait]
impl Gate for LocalDesktop {
    async fn open(&self) -> Result<Access, SharingError> {
        allowed()?;
        let windows = WindowServer::connect().map_err(|error| failed("macOS does not report its windows.", &error))?;
        let pointer = follow_pointer().await.map_err(|error| failed("macOS does not tell where the pointer is.", &error))?;
        let input = Events::new().map_err(|error| SharingError(error.0))?;
        let screen = ScreenCaptureKit::open().await.map_err(|error| failed("No picture of the screen.", &error))?;
        let user = UserInput::watch();
        let desktop = windows.desktop();
        let screens = desktop.borrow().screens.clone();
        Ok(Access {
            pointer,
            input: Arc::new(input),
            inspector: Arc::new(Ax::default()),
            programs: Arc::new(System::default()),
            user_input: Some(user.noticed()),
            grant: Box::new(Shared { ended: screen.ended(), closed: CancellationToken::new(), screens, desktop, _user: user }),
            windows: Arc::new(windows),
            screen: Arc::new(screen),
        })
    }
}

/// Both permissions are asked for at once, so that the user finds both switches.
fn allowed() -> Result<(), SharingError> {
    // SAFETY: a constant of the system, and a dictionary with the documented types.
    let may_control = unsafe {
        let ask = CFDictionary::from_slices(&[kAXTrustedCheckOptionPrompt], &[CFBoolean::new(true)]);
        AXIsProcessTrustedWithOptions(Some(ask.as_ref()))
    };
    let may_look = CGPreflightScreenCaptureAccess() || CGRequestScreenCaptureAccess();
    let missing = match (may_look, may_control) {
        (true, true) => return Ok(()),
        (false, true) => "Screen & System Audio Recording",
        (true, false) => "Accessibility",
        (false, false) => "Accessibility and in Screen & System Audio Recording",
    };
    let restart = if may_look { "" } else { " Then open Cloudglide again." };
    Err(SharingError(format!("Allow Cloudglide in System Settings, Privacy & Security, {missing}.{restart}")))
}

struct Shared {
    ended: CancellationToken,
    closed: CancellationToken,
    desktop: watch::Receiver<Desktop>,
    /// The pictures are of these, the ones that were there at the start.
    screens: Vec<Screen>,
    _user: UserInput,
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
fn failed(what: &str, error: &dyn std::fmt::Display) -> SharingError {
    eprintln!("{what} {error}");
    SharingError(what.to_owned())
}
