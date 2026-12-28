//! Skyplane's assistant logic.
//!
//! Nothing here touches a desktop, a network or a microphone. The turn engine reaches those through
//! the traits in [`ports`], so this crate builds and tests on a machine without a display.
//! `linux/docs/core-map.md` lists which module holds each file of the former Swift app.

pub mod assistant;
pub mod capabilities;
pub mod clock;
pub mod confirmation;
pub mod controls;
pub mod coordinates;
pub mod desktop_control;
pub mod desktop_request;
pub mod drag_gesture;
pub mod engine;
pub mod held_input;
pub mod hotkey;
pub mod key_chord;
pub mod keys;
mod live_observation;
pub mod memory;
pub mod models;
pub mod movement;
pub mod onboarding;
pub mod phrases;
pub mod pointer_glide;
pub mod pointer_trajectory;
pub mod ports;
pub mod private_files;
pub mod routines;
pub mod safety;
pub mod secrets;
pub mod speech_cleanup;
pub mod stroke;
pub mod system;
pub mod text;
pub mod trace;
pub mod vad;
pub mod vocabulary;
pub mod voice_sleep;
