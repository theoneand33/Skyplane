//! Where API keys are kept.

use async_trait::async_trait;
use secret_service::{EncryptionType, Error, SecretService};
use std::collections::HashMap;

/// Keys by the id of the provider they belong to.
#[async_trait]
pub trait KeyStore: Send + Sync {
    async fn load(&self, id: &str) -> Result<Option<String>, KeyError>;
    async fn save(&self, id: &str, key: &str) -> Result<(), KeyError>;
    async fn delete(&self, id: &str) -> Result<(), KeyError>;
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum KeyError {
    #[error("The system keyring stayed locked.")]
    Locked,
    #[error("The system keyring is not available.")]
    Unavailable,
}

impl From<Error> for KeyError {
    fn from(error: Error) -> Self {
        match error {
            Error::Locked | Error::Prompt => Self::Locked,
            _ => Self::Unavailable,
        }
    }
}

/// The desktop's keyring over the Secret Service interface. On Plasma that is KWallet, which may ask
/// the user to unlock it.
pub struct Keyring;

/// Tells Cloudglide's entries from those of other apps.
fn attributes(id: &str) -> HashMap<&str, &str> {
    HashMap::from([("application", "cloudglide"), ("provider", id)])
}

#[async_trait]
impl KeyStore for Keyring {
    async fn load(&self, id: &str) -> Result<Option<String>, KeyError> {
        let service = SecretService::connect(EncryptionType::Dh).await?;
        let found = service.search_items(attributes(id)).await?;
        let Some(item) = found.unlocked.first().or(found.locked.first()) else { return Ok(None) };
        item.unlock().await?;
        Ok(String::from_utf8(item.get_secret().await?).ok())
    }

    async fn save(&self, id: &str, key: &str) -> Result<(), KeyError> {
        let service = SecretService::connect(EncryptionType::Dh).await?;
        let collection = service.get_default_collection().await?;
        collection.unlock().await?;
        let label = format!("Cloudglide: {id}");
        let replace = true;
        collection.create_item(&label, attributes(id), key.as_bytes(), replace, "text/plain").await?;
        Ok(())
    }

    async fn delete(&self, id: &str) -> Result<(), KeyError> {
        let service = SecretService::connect(EncryptionType::Dh).await?;
        let found = service.search_items(attributes(id)).await?;
        for item in found.unlocked.iter().chain(&found.locked) {
            item.unlock().await?;
            item.delete().await?;
        }
        Ok(())
    }
}
