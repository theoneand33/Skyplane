use super::{KeyError, KeyStore};
use async_trait::async_trait;
use security_framework::base::Error;
use security_framework::passwords::{delete_generic_password, get_generic_password, set_generic_password};

/// Earlier versions of Cloudglide for macOS kept their keys under this name too.
const SERVICE: &str = "com.cloudglide.api-keys";
/// What the system answers when there is no such key.
const NOT_FOUND: i32 = -25300;
/// The user has not let Cloudglide in, or could not be asked.
const REFUSED: [i32; 3] = [-128, -25293, -25308];

/// The user's keychain. macOS may ask the user before it gives a key to another version of Cloudglide.
pub struct Keyring;

impl From<Error> for KeyError {
    fn from(error: Error) -> Self {
        if REFUSED.contains(&error.code()) { Self::Locked } else { Self::Unavailable }
    }
}

/// The question to the user holds up the thread. No such key is not an error.
async fn ask<T: Send + 'static>(question: impl FnOnce() -> Result<T, Error> + Send + 'static) -> Result<Option<T>, KeyError> {
    match tokio::task::spawn_blocking(question).await.map_err(|_| KeyError::Unavailable)? {
        Ok(answer) => Ok(Some(answer)),
        Err(error) if error.code() == NOT_FOUND => Ok(None),
        Err(error) => Err(error.into()),
    }
}

#[async_trait]
impl KeyStore for Keyring {
    async fn load(&self, id: &str) -> Result<Option<String>, KeyError> {
        let id = id.to_owned();
        let key = ask(move || get_generic_password(SERVICE, &id)).await?;
        Ok(key.and_then(|key| String::from_utf8(key).ok()))
    }

    async fn save(&self, id: &str, key: &str) -> Result<(), KeyError> {
        let (id, key) = (id.to_owned(), key.to_owned());
        ask(move || set_generic_password(SERVICE, &id, key.as_bytes())).await.map(drop)
    }

    async fn delete(&self, id: &str) -> Result<(), KeyError> {
        let id = id.to_owned();
        ask(move || delete_generic_password(SERVICE, &id)).await.map(drop)
    }
}
