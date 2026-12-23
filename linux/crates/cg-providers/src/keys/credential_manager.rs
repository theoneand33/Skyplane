#![allow(unsafe_code)]

use super::{KeyError, KeyStore};
use async_trait::async_trait;
use windows::Win32::Foundation::ERROR_NOT_FOUND;
use windows::Win32::Security::Credentials::{
    CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW, CredWriteW,
};
use windows::core::{Error, HSTRING, PWSTR};

/// The user's credentials in Windows, which only their account can read. Windows never asks about them.
pub struct Keyring;

impl From<Error> for KeyError {
    fn from(_: Error) -> Self {
        Self::Unavailable
    }
}

/// Tells Skyplane's entries from those of other apps.
fn target(id: &str) -> HSTRING {
    format!("Skyplane: {id}").into()
}

/// No such key is not an error.
fn found<T>(answer: Result<T, Error>) -> Result<Option<T>, KeyError> {
    match answer {
        Ok(answer) => Ok(Some(answer)),
        Err(error) if error.code() == ERROR_NOT_FOUND.to_hresult() => Ok(None),
        Err(error) => Err(error.into()),
    }
}

#[async_trait]
impl KeyStore for Keyring {
    async fn load(&self, id: &str) -> Result<Option<String>, KeyError> {
        let mut entry: *mut CREDENTIALW = std::ptr::null_mut();
        // SAFETY: Windows fills in `entry` when it answers with success. It is freed after the key was copied.
        unsafe {
            if found(CredReadW(&target(id), CRED_TYPE_GENERIC, None, &mut entry))?.is_none() {
                return Ok(None);
            }
            let (bytes, length) = ((*entry).CredentialBlob, (*entry).CredentialBlobSize as usize);
            let key = if length == 0 { Vec::new() } else { std::slice::from_raw_parts(bytes, length).to_vec() };
            CredFree(entry.cast());
            Ok(String::from_utf8(key).ok())
        }
    }

    async fn save(&self, id: &str, key: &str) -> Result<(), KeyError> {
        let (target, user, mut key) = (target(id), HSTRING::from("API key"), key.as_bytes().to_vec());
        let entry = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            // Windows changes neither of the texts.
            TargetName: PWSTR(target.as_ptr().cast_mut()),
            UserName: PWSTR(user.as_ptr().cast_mut()),
            CredentialBlob: key.as_mut_ptr(),
            CredentialBlobSize: key.len() as u32,
            // For all sessions of the user, but not for their other computers.
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..Default::default()
        };
        // SAFETY: everything that `entry` points to lives until the end of this function.
        Ok(unsafe { CredWriteW(&entry, 0) }?)
    }

    async fn delete(&self, id: &str) -> Result<(), KeyError> {
        // SAFETY: the name is a valid text.
        found(unsafe { CredDeleteW(&target(id), CRED_TYPE_GENERIC, None) }).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_key_is_kept_replaced_and_removed() {
        let id = format!("test-{}", std::process::id());
        assert_eq!(Keyring.load(&id).await.unwrap(), None);
        for key in ["sk-first", "sk-zweiter-schlüssel"] {
            Keyring.save(&id, key).await.unwrap();
            assert_eq!(Keyring.load(&id).await.unwrap().as_deref(), Some(key));
        }
        Keyring.delete(&id).await.unwrap();
        assert_eq!(Keyring.load(&id).await.unwrap(), None);
        Keyring.delete(&id).await.expect("a key that is not there is no error");
    }
}
