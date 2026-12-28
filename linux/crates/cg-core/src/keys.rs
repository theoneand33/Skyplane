//! API keys: where they are kept, and whose they are.

use crate::system::KEYRING;
use async_trait::async_trait;

/// Keys by the id of what they are for.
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

/// Keys that show whose they are.
const OWNERS: [(&str, &str); 5] =
    [("sk-or-", "openrouter"), ("gsk_", "groq"), ("sk-proj-", "openai"), ("sk-ant-", "anthropic"), ("AIza", "gemini")];

/// The key without surrounding space, unless it cannot be one of `company`. This catches a key that was pasted into the
/// wrong field before it is sent to the wrong company.
pub fn usable<'k>(key: &'k str, company: &str) -> Option<&'k str> {
    let is_foreign = |key: &str| OWNERS.iter().any(|(prefix, owner)| key.starts_with(prefix) && *owner != company);
    printable(key).filter(|key| !is_foreign(key))
}

/// The same for a server that can be anyone's. A key goes into a header, which takes no other characters.
pub fn printable(key: &str) -> Option<&str> {
    Some(key.trim()).filter(|key| !key.is_empty() && key.bytes().all(|byte| byte.is_ascii_graphic()))
}
