//! The user's consent, for as long as it holds.

use async_trait::async_trait;

/// The consent itself.
#[async_trait]
pub trait Grant: Send + Sync {
    /// Returns when the user takes it back.
    async fn ended(&self);
    async fn close(&self);
}
