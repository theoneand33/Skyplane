use super::{KeyError, KeyStore};
use ::secret_service::{EncryptionType, Error, SecretService};
use async_trait::async_trait;
use std::collections::HashMap;

fn reason(error: Error) -> KeyError {
    match error {
        Error::Locked | Error::Prompt => KeyError::Locked,
        _ => KeyError::Unavailable,
    }
}

/// The desktop's keyring over the Secret Service interface. It may ask the user to
/// unlock it.
pub struct Keyring;

/// Tells Skyplane's entries from those of other apps.
fn attributes(id: &str) -> HashMap<&str, &str> {
    HashMap::from([("application", "skyplane-desktop"), ("provider", id)])
}

#[async_trait]
impl KeyStore for Keyring {
    async fn load(&self, id: &str) -> Result<Option<String>, KeyError> {
        load(id).await.map_err(reason)
    }

    async fn save(&self, id: &str, key: &str) -> Result<(), KeyError> {
        save(id, key).await.map_err(reason)
    }

    async fn delete(&self, id: &str) -> Result<(), KeyError> {
        delete(id).await.map_err(reason)
    }
}

async fn load(id: &str) -> Result<Option<String>, Error> {
    let service = SecretService::connect(EncryptionType::Dh).await?;
    let found = service.search_items(attributes(id)).await?;
    let Some(item) = found.unlocked.first().or(found.locked.first()) else { return Ok(None) };
    item.unlock().await?;
    Ok(String::from_utf8(item.get_secret().await?).ok())
}

async fn save(id: &str, key: &str) -> Result<(), Error> {
    let service = SecretService::connect(EncryptionType::Dh).await?;
    let collection = service.get_default_collection().await?;
    collection.unlock().await?;
    let label = format!("Skyplane: {id}");
    let replace = true;
    collection.create_item(&label, attributes(id), key.as_bytes(), replace, "text/plain").await?;
    Ok(())
}

async fn delete(id: &str) -> Result<(), Error> {
    let service = SecretService::connect(EncryptionType::Dh).await?;
    let found = service.search_items(attributes(id)).await?;
    for item in found.unlocked.iter().chain(&found.locked) {
        item.unlock().await?;
        item.delete().await?;
    }
    Ok(())
}
