//! The voice models the user can choose from. All run in transcribe.cpp.

use std::path::{Path, PathBuf};

/// Where a file comes from, and what it must be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Source<'a> {
    pub url: &'a str,
    pub bytes: u64,
    pub sha256: &'a str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VoiceModel {
    pub id: &'static str,
    pub name: &'static str,
    pub short_name: &'static str,
    pub badge: &'static str,
    pub size_label: &'static str,
    pub file_name: &'static str,
    pub source: Source<'static>,
}

/// The first one is the default.
pub static CATALOG: [VoiceModel; 4] = [
    VoiceModel {
        id: "cohere-transcribe-2.0-nano",
        name: "Cohere Transcribe 2 Nano",
        short_name: "Cohere 2",
        badge: "Default · 14 languages",
        size_label: "~503 MB",
        file_name: "cohere-transcribe-2.0-nano-Q8_0.gguf",
        source: Source {
            url: "https://huggingface.co/handy-computer/cohere-transcribe-2.0-nano-gguf/resolve/e964315c3683c5c767418452ccce0819f455ac11/cohere-transcribe-2.0-nano-Q8_0.gguf",
            bytes: 527_797_280,
            sha256: "2afb16bce03e75f2c25aefc3dbc0eaba8734a98a6ddb3bba50147d6b6fcbcd89",
        },
    },
    VoiceModel {
        id: "parakeet-tdt-0.6b-v3",
        name: "NVIDIA Parakeet TDT v3",
        short_name: "Parakeet v3",
        badge: "Fastest · 25 languages",
        size_label: "~524 MB",
        file_name: "parakeet-tdt-0.6b-v3-Q5_K_M.gguf",
        source: Source {
            url: "https://huggingface.co/handy-computer/parakeet-tdt-0.6b-v3-gguf/resolve/d8d8c32cb2017c57e5307767343e97870f8a7f53/parakeet-tdt-0.6b-v3-Q5_K_M.gguf",
            bytes: 548_946_272,
            sha256: "cc722e76adc1a629fc0b2535de879d99b8160d07ad4c0215e2ca7d7ea0ae4b8f",
        },
    },
    VoiceModel {
        id: "whisper-large-v3-turbo",
        name: "Whisper Large v3 Turbo",
        short_name: "Whisper Turbo",
        badge: "99+ languages",
        size_label: "~591 MB",
        file_name: "whisper-large-v3-turbo-Q5_K_M.gguf",
        source: Source {
            url: "https://huggingface.co/handy-computer/whisper-large-v3-turbo-gguf/resolve/18ada752005f5fddef499256f9a458d0b37a203a/whisper-large-v3-turbo-Q5_K_M.gguf",
            bytes: 619_628_096,
            sha256: "06fc9923c09fb3ae878ea12c34d1be3ed18fad039ab14b4b045c7b6c40af56b2",
        },
    },
    VoiceModel {
        id: "moonshine-streaming-small",
        name: "Moonshine Streaming Small",
        short_name: "Moonshine",
        badge: "Ultra-light · English",
        size_label: "~189 MB",
        file_name: "moonshine-streaming-small-Q8_0.gguf",
        source: Source {
            url: "https://huggingface.co/handy-computer/moonshine-streaming-small-gguf/resolve/e53f28b0cb90308390c852068b950a1aadd238b0/moonshine-streaming-small-Q8_0.gguf",
            bytes: 198_506_848,
            sha256: "d03670f69629b649085d0f44a63d97668b4119117cc9611a4e4ad94341713dfc",
        },
    },
];

impl VoiceModel {
    /// The model with this id, or the default one.
    pub fn find(id: Option<&str>) -> &'static VoiceModel {
        CATALOG.iter().find(|model| Some(model.id) == id).unwrap_or(&CATALOG[0])
    }

    pub fn path(&self, folder: &Path) -> PathBuf {
        folder.join(self.file_name)
    }

    pub fn is_installed(&self, folder: &Path) -> bool {
        self.path(folder).is_file()
    }
}
