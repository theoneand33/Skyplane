//! Everything that turns a [`cg_core::models::TurnContext`] into a decision by some AI model.
//!
//! [`cli`] talks to subscription command-line tools that are already signed in, [`api`] to services
//! that need a key. Both use one prompt and one answer format, in [`prompt`] and [`decision`]. [`skydive`] is a
//! model for desktops, with commands of its own.
//! [`registry`] knows them all by id.

pub mod api;
pub mod cli;
pub mod decision;
pub mod keys;
pub mod prompt;
pub mod registry;
pub mod skydive;

/// How Skyplane names itself to the services and tools it talks to.
const VERSION: &str = env!("CARGO_PKG_VERSION");
