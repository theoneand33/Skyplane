use cg_core::memory::{LogKind, MemoryError, MemoryScope, MemoryStore};
use cg_core::secrets;

/// Put together here, so that no scanner takes them for real ones.
fn keys() -> Vec<(String, &'static str)> {
    let long = "a1B2".repeat(8);
    [
        ("sk-", "an API key"),
        ("gsk_", "an API key"),
        ("ghp_", "a GitHub token"),
        ("github_pat_", "a GitHub token"),
        ("glpat-", "a GitLab token"),
        ("xoxb-", "a Slack token"),
        ("AIza", "a Google API key"),
        ("Authorization: Bearer ", "an access token"),
    ]
    .map(|(prefix, kind)| (format!("{prefix}{long}"), kind))
    .into_iter()
    .chain([(format!("AKIA{}", "A1B2".repeat(4)), "an AWS key"), ("-----BEGIN RSA PRIVATE KEY-----".into(), "a private key")])
    .collect()
}

#[test]
fn keys_and_tokens_are_told_from_words() {
    for (key, kind) in keys() {
        assert_eq!(secrets::find(&format!("it is {key}, keep it")), Some(kind), "{key}");
    }
    for before in ["key%3Dsk-", "\\nsk-", "key\\u003dsk-", "\\nghp_"] {
        let text = format!("{before}{0}{0}", "a1B2c3D4e5F6");
        assert!(secrets::find(&text).is_some(), "{text}");
    }
    for text in [
        "ask-me-anything-about-this-text",
        "desk-setup-ideas-for-small-rooms-2025",
        "https://example.com/task-management-best-practices-2025",
        "https://example.com/?q=%20desk-setup-ideas-for-small-rooms-2025",
        "the bearer of good news",
        "a token of thanks",
        "Open sk_learn_classifiers.py",
        "task_live_now",
    ] {
        assert_eq!(secrets::find(text), None, "{text}");
    }
}

#[test]
fn no_key_gets_into_the_memory() {
    let store = MemoryStore::in_memory().unwrap();
    for (key, _) in keys() {
        assert!(matches!(store.upsert_note(MemoryScope::Global, "leak", &key), Err(MemoryError::SecretRejected(_))), "{key}");
        store.append_history(1, "user", &key).unwrap();
        assert!(!store.recent_history(1, 1).unwrap()[0].text.contains(&key), "{key}");
        store.log(LogKind::Heard, &key, "", None).unwrap();
        assert!(!store.action_log().unwrap()[0].text.contains(&key), "{key}");
    }
}
