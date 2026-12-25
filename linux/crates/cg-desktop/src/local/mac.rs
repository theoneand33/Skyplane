#![allow(unsafe_code)]

use super::{Shared, failed};
use crate::accessibility::Ax;
use crate::apps::System;
use crate::capture::ScreenCaptureKit;
use crate::input::{Events, UserInput};
use crate::session::{Access, Gate};
use crate::windows::{WindowServer, Windows, follow_pointer};
use async_trait::async_trait;
use cg_core::ports::SharingError;
use objc2_application_services::{AXIsProcessTrustedWithOptions, kAXTrustedCheckOptionPrompt};
use objc2_core_foundation::{CFBoolean, CFDictionary};
use objc2_core_graphics::{CGPreflightScreenCaptureAccess, CGRequestScreenCaptureAccess};
use std::sync::Arc;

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
        Ok(Access {
            pointer,
            input: Arc::new(input),
            inspector: Arc::new(Ax::default()),
            programs: Arc::new(System::default()),
            media: None,
            user_input: Some(user.noticed()),
            grant: Box::new(Shared::new(screen.ended(), windows.desktop(), user)),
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
    let restart = if may_look { "" } else { " Then open Skyplane again." };
    Err(SharingError(format!("Allow Skyplane in System Settings, Privacy & Security, {missing}.{restart}")))
}
