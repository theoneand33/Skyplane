//! Where API keys are kept.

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

use async_trait::async_trait;
use cg_core::system::KEYRING;

/// Keys by the id of the provider they belong to.
#[async_trait]
pub trait KeyStore: Send + Sync {
    async fn load(&self, id: &str) -> Result<Option<String>, KeyError>;
    async fn save(&self, id: &str, key: &str) -> Result<(), KeyError>;
    async fn delete(&self, id: &str) -> Result<(), KeyError>;
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum KeyError {
    #[error("The system {KEYRING} stayed locked. Unlock it, then try again.")]
    Locked,
    #[error("The system {KEYRING} is not available. Start or unlock it, then try again.")]
    Unavailable,
}
