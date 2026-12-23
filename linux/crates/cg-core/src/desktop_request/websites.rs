//! Websites that people call by a name, and that have one address for everybody.

use crate::text::fold;

#[derive(Debug, PartialEq, Eq)]
pub struct Website {
    pub name: &'static str,
    pub url: &'static str,
    /// What else it is called, folded.
    also: &'static [&'static str],
}

/// The website called `said`, by its name or its address. An address with a path is another place, and one
/// that is not listed can be the name of a file.
pub fn called(said: &str) -> Option<&'static Website> {
    let said = fold(said.trim());
    let host = without_scheme(&said).trim_end_matches('/');
    WEBSITES.iter().find(|site| fold(site.name) == said || site.also.contains(&host) || without_scheme(site.url) == host)
}

fn without_scheme(url: &str) -> &str {
    let host = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")).unwrap_or(url);
    host.strip_prefix("www.").unwrap_or(host)
}

const fn site(name: &'static str, url: &'static str, also: &'static [&'static str]) -> Website {
    Website { name, url, also }
}

const WEBSITES: &[Website] = &[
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
