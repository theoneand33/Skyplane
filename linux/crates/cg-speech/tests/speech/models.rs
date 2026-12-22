use cg_speech::models::{CATALOG, VoiceModel};

#[test]
fn every_model_is_pinned() {
    let ids: Vec<&str> = CATALOG.iter().map(|model| model.id).collect();
    assert_eq!(
        ids,
        ["cohere-transcribe-2.0-nano", "parakeet-tdt-0.6b-v3", "whisper-large-v3-turbo", "moonshine-streaming-small"]
    );
    for VoiceModel { id, file_name, source, .. } in &CATALOG {
        assert!(source.sha256.len() == 64 && source.sha256.bytes().all(|byte| byte.is_ascii_hexdigit()), "{id}");
        assert!(source.bytes > 100_000_000, "{id}");
        assert!(source.url.starts_with("https://huggingface.co/handy-computer/") && source.url.ends_with(file_name), "{id}");
    }
}

#[test]
fn an_unknown_model_means_the_default() {
    assert_eq!(VoiceModel::find(Some("parakeet-tdt-0.6b-v3")).short_name, "Parakeet v3");
    for id in [None, Some("unknown")] {
        assert_eq!(VoiceModel::find(id).id, "cohere-transcribe-2.0-nano");
    }
}
