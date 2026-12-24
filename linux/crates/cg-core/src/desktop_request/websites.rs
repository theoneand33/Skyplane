//! Websites: those that people call by a name and that have one address for everybody, and any other by its
//! address.

use crate::text::{fold, pattern};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Website {
    pub name: String,
    pub url: String,
}

struct Listed {
    name: &'static str,
    url: &'static str,
    /// What else it is called, folded.
    also: &'static [&'static str],
}

/// The website called `said`, by its name or its address.
pub fn called(said: &str) -> Option<Website> {
    let folded = fold(said.trim());
    let host = without_scheme(&folded).trim_end_matches('/');
    WEBSITES
        .iter()
        .find(|site| fold(site.name) == folded || site.also.contains(&host) || without_scheme(site.url) == host)
        .map(|site| Website { name: site.name.into(), url: site.url.into() })
        .or_else(|| at_address(said.trim()))
}

/// The addresses in `text` that are not listed, without what comes after the host.
pub fn unlisted_in(text: &str) -> Vec<String> {
    let clean = |word: &str| word.trim_matches(|c: char| !c.is_alphanumeric()).to_owned();
    let words = text.split_whitespace().map(clean).filter(|word| word.contains('.'));
    let hosts = words.filter_map(|word| Some(without_scheme(&at_address(&word)?.name).to_owned()));
    let is_listed = |host: &str| WEBSITES.iter().any(|site| site.also.contains(&host) || without_scheme(site.url) == host);
    hosts.filter(|host| !is_listed(host)).collect()
}

/// The website at an address that is not listed. Without a scheme or "www." it has to end like most
/// addresses do, because "notes.md" and "setup.sh" are more likely files.
fn at_address(said: &str) -> Option<Website> {
    let address =
        pattern!(r#"^(?i)(?:https?://)?((?:[a-z0-9](?:[a-z0-9-]*[a-z0-9])?\.)+[a-z]{2,})(?::\d{1,5})?(?:[/?\#][!-~]*)?$"#);
    let host = address.capture(said)?.to_lowercase();
    let has_scheme = said.contains("://") && !said.to_lowercase().starts_with(&host);
    let ending = host.rsplit('.').next()?;
    if !has_scheme && !host.starts_with("www.") && !ENDINGS.contains(&ending) {
        return None;
    }
    let url = if has_scheme { said.to_owned() } else { format!("https://{said}") };
    // The executor knows an address by its scheme in small letters.
    let (scheme, rest) = url.split_once("://")?;
    Some(Website { url: format!("{}://{rest}", scheme.to_lowercase()), name: host })
}

/// Endings of addresses that are no common endings of files.
const ENDINGS: &[&str] = &[
    "ar", "at", "au", "be", "br", "ca", "ch", "cl", "co", "com", "de", "dev", "edu", "es", "eu", "fr", "gov", "ie", "io", "it",
    "jp", "mx", "net", "nl", "nz", "org", "pt", "tv", "uk", "us",
];

fn without_scheme(url: &str) -> &str {
    let host = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")).unwrap_or(url);
    host.strip_prefix("www.").unwrap_or(host)
}

const fn site(name: &'static str, url: &'static str, also: &'static [&'static str]) -> Listed {
    Listed { name, url, also }
}

const WEBSITES: &[Listed] = &[
    site("ChatGPT", "https://chatgpt.com", &["chat gpt"]),
    site("Claude", "https://claude.ai", &[]),
    site("Facebook", "https://www.facebook.com", &[]),
    site("GitHub", "https://github.com", &["git hub"]),
    site("GitLab", "https://gitlab.com", &["git lab"]),
    site("Gmail", "https://mail.google.com", &["gmail.com", "google mail"]),
    site("Google", "https://www.google.com", &[]),
    site("Google Calendar", "https://calendar.google.com", &[]),
    site("Google Docs", "https://docs.google.com", &[]),
    site("Google Drive", "https://drive.google.com", &[]),
    site("Google Maps", "https://maps.google.com", &[]),
    site("Google Translate", "https://translate.google.com", &["google traductor"]),
    site("Hacker News", "https://news.ycombinator.com", &[]),
    site("Instagram", "https://www.instagram.com", &[]),
    site("LinkedIn", "https://www.linkedin.com", &["linked in"]),
    site("Netflix", "https://www.netflix.com", &[]),
    site("Pinterest", "https://www.pinterest.com", &[]),
    site("Reddit", "https://www.reddit.com", &[]),
    site("Stack Overflow", "https://stackoverflow.com", &["stackoverflow"]),
    site("TikTok", "https://www.tiktok.com", &["tik tok"]),
    site("Twitch", "https://www.twitch.tv", &[]),
    site("Twitter", "https://x.com", &["twitter.com"]),
    site("Wikipedia", "https://www.wikipedia.org", &[]),
    site("YouTube", "https://www.youtube.com", &["you tube"]),
    site("YouTube Music", "https://music.youtube.com", &[]),
];
