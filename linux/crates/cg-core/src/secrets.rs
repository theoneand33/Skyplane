//! Recognises keys and tokens in text, so that none is written down, shown or sent anywhere it need not go.

use crate::text::pattern;

/// What kind of key or token `text` holds, if it is one of a well-known form.
pub fn find(text: &str) -> Option<&'static str> {
    let kinds = [
        (pattern!(r"(?<![A-Za-z0-9])sk[-_](?:ant-|proj-|live[-_]|test[-_])"), "an API key"),
        // In an address or an escaped text, the letters of an escape can come right before a key. Any other letter makes
        // it a word, such as "desk-setup-ideas-2025".
        (pattern!(r"(?:(?<![A-Za-z0-9])|%[0-9A-Fa-f]{2}|\\[nrt]|\\u[0-9A-Fa-f]{4})sk-[A-Za-z0-9_-]{16,}"), "an API key"),
        // Without a digit it can be the name of a file.
        (pattern!(r"(?<![A-Za-z0-9])sk_(?=[A-Za-z_-]*[0-9])[A-Za-z0-9_-]{16,}"), "an API key"),
        (pattern!("ghp_[A-Za-z0-9]{20,}"), "a GitHub token"),
        (pattern!("AIza[0-9A-Za-z_-]{30,}"), "a Google API key"),
        (pattern!(r"(?<![A-Za-z0-9])pk_(?:live|test)_[A-Za-z0-9]{12,}"), "an API key"),
        (pattern!(r"(?<![A-Za-z0-9])gsk_[A-Za-z0-9]{20,}"), "an API key"),
        (pattern!(r"(?<![A-Za-z0-9])(?:gh[pousr]_[A-Za-z0-9]{16,}|github_pat_[A-Za-z0-9_]{20,})"), "a GitHub token"),
        (pattern!(r"(?<![A-Za-z0-9])glpat-[A-Za-z0-9_-]{16,}"), "a GitLab token"),
        (pattern!(r"(?<![A-Za-z0-9])xox[baprs]-[A-Za-z0-9-]{12,}"), "a Slack token"),
        (pattern!(r"(?<![A-Za-z0-9])AIza[0-9A-Za-z_-]{20,}"), "a Google API key"),
        (pattern!(r"(?<![A-Za-z0-9])AKIA[0-9A-Z]{16}(?![A-Za-z0-9])"), "an AWS key"),
        (pattern!("-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----"), "a private key"),
        (pattern!(r"(?<![A-Za-z0-9])eyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}"), "an access token"),
        (pattern!(r"(?i)\bauthorization\s*:\s*bearer\s+\S+"), "an access token"),
        (pattern!(r"(?i)\bbearer\s+[A-Za-z0-9._-]{20,}"), "an access token"),
    ];
    kinds.into_iter().find(|(pattern, _)| pattern.is_match(text)).map(|(_, kind)| kind)
}

/// Whether `text` names a file that usually holds keys.
pub(crate) fn names_key_file(text: &str) -> bool {
    pattern!(
        r#"(?i)(?:^|[\s/\\:"'(\[])(?:\.env(?:\.[a-z0-9_-]+)?|id_rsa|id_ed25519|credentials\.json|secrets\.ya?ml|secrets\.json|[^\s/\\]+\.(?:pem|p12|keychain))(?=$|[\s:|)\]"'])"#
    )
    .is_match(text)
}

/// Whether `text` tells a secret together with what it is, such as "password: 1234".
pub(crate) fn tells(text: &str) -> bool {
    pattern!(
        r"(?i)\b(?:password|passcode|passphrase|secret|api[\s_-]?key|access[\s_-]?token|private[\s_-]?key|cvv|cvc|ssn)\s*[:=]\s*\S+"
    )
    .is_match(text)
}
