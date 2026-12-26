//! The system's own store for API keys.

#[cfg(windows)]
mod credential_manager;
#[cfg(target_os = "macos")]
mod keychain;
#[cfg(target_os = "linux")]
mod secret_service;

#[cfg(windows)]
pub use credential_manager::Keyring;
#[cfg(target_os = "macos")]
pub use keychain::Keyring;
#[cfg(target_os = "linux")]
pub use secret_service::Keyring;

use cg_core::keys::{KeyError, KeyStore};
