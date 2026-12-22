//! The voice models, as the setup needs them.

use crate::folders;
use async_trait::async_trait;
use cg_speech::download::download;
use cg_speech::models::VoiceModel;
use cg_speech::voice::LocalVoice;
use tokio_util::sync::CancellationToken;

/// Receives the share that has arrived, from 0 to 1.
pub type Progress = Box<dyn Fn(f32) + Send + Sync>;

#[async_trait]
pub trait Voices: Send + Sync {
    fn is_installed(&self, model: &VoiceModel) -> bool;
    /// Uses this model from now on.
    fn select(&self, model: &'static VoiceModel);
    /// Dropping it stops the download. The next one goes on from there.
    async fn download(&self, model: &'static VoiceModel, progress: Progress) -> Result<(), String>;
}

#[async_trait]
impl Voices for LocalVoice {
    fn is_installed(&self, model: &VoiceModel) -> bool {
        model.is_installed(&folders::models())
    }

    fn select(&self, model: &'static VoiceModel) {
        Self::select(self, model);
    }

    async fn download(&self, model: &'static VoiceModel, progress: Progress) -> Result<(), String> {
        let path = model.path(&folders::models());
        let report = move |share: f64| progress(share as f32);
        download(&model.source, &path, &CancellationToken::new(), report).await.map_err(|error| error.to_string())
    }
}
