//! Recognises a search on a website that has an address for its results, such as "search YouTube for cats", so that
//! one address is all it takes.

use super::opening::names_something_new;
use super::websites::{self, Website};
use super::{MAX_QUERY_LENGTH, PRONOUNS, has_several_sentences, trim_outer, without_quotes};
use crate::text::{fold_words, pattern};

/// "Google Chrome" is more likely that application than a search for "chrome". Those with an address are known already.
const GOOGLE_NAMES: &[&str] = &[
    "ads",
    "analytics",
    "assistant",
    "chat",
    "chrome",
    "classroom",
    "cloud",
    "contacts",
    "earth",
    "fit",
    "forms",
    "gemini",
    "home",
    "keep",
    "lens",
    "meet",
    "messages",
    "news",
    "one",
    "pay",
    "photos",
    "play",
    "play store",
    "scholar",
    "sheets",
    "slides",
    "store",
    "tasks",
    "translate",
    "tv",
    "wallet",
];

/// The page with the results.
pub(super) fn parse(request: &str) -> Option<Website> {
    let google = pattern!(r"(?i)^google\s+(.+)$").capture(request);
    let google = google.filter(|query| !GOOGLE_NAMES.contains(&&*fold_words(query))).map(|query| ("Google", query));
    // "Google Maps" is a website of its own.
    if websites::called(request).is_some() {
        return None;
    }
    let (site, query) = google.or_else(|| on_site(request)).or_else(|| after_opening(request))?;
    let query = without_quotes(trim_outer(query)).trim();
    // Another step could follow, or a name with such a word in it.
    let is_one = !has_several_sentences(query) && !pattern!(r"(?i)[,;:]|\s(?:and|then|y|luego)\s").is_match(query);
    let words = fold_words(query);
    let names_it = names_something_new(&words) && !PRONOUNS.contains(&&*words) && !says_how(&words);
    if is_one && names_it && query.chars().count() <= MAX_QUERY_LENGTH { websites::results(site, query) } else { None }
}

/// Whether `words`, which are folded, also tell where or how to search, as in "cats in a new tab".
fn says_how(words: &str) -> bool {
    pattern!(
        r"\b(?:again|otra vez|de nuevo|sorted|ordenad[oa]s?|for me|para mi|incognito|something about|algo sobre|(?:in|on|with|en|con) (?:(?:a|an|the|my|un|una|el|la|mi) )?(?:new|another|other|private|nueva|otra|privada|browser|navegador|background|firefox|chrome|chromium|edge|safari|brave|opera|vivaldi))\b"
    )
    .is_match(words)
}

/// The website that is opened first in "go to YouTube and search for", which the search itself opens.
pub(super) fn opens_for_search(first: &str, rest: &str) -> bool {
    let searches = pattern!(r"(?i)^(?:search|look|busca|buscar)\b");
    searches.is_match(rest) && site_to_open(first).is_some_and(websites::has_results)
}

/// "Search for cats on YouTube", "search YouTube for cats" and "busca en YouTube gatos".
fn on_site(request: &str) -> Option<(&str, &str)> {
    let last = pattern!(r"(?i)^.*\s(?:on|in|en)\s+(\S.*)$");
    if let Some(query) = searched(request)
        && let Some(site) = last.capture(query).filter(|site| websites::has_results(site))
    {
        let before = &query[..query.len() - site.len()].trim_end();
        return Some((site, before.rsplit_once(char::is_whitespace)?.0));
    }
    let place = pattern!(r"(?i)^(?:search(?:\s+on|\s+in)?|look\s+(?:on|in)|busca(?:r)?\s+en)\s+(\S.*)$").capture(request)?;
    // The longest name counts, as in "Google Maps".
    let ends = place.match_indices(char::is_whitespace).map(|(at, _)| at);
    let end = ends.rev().find(|end| websites::has_results(&place[..*end]))?;
    let (site, rest) = place.split_at(end);
    let (named, asked) = (pattern!(r"(?i)\s(?:on|in|en)\s"), pattern!(r"(?i)^\s+(?:for|por)\s+(\S.*)$"));
    // "Search GitHub actions" can be a search for just that.
    let is_place = named.is_match(&request[..request.len() - place.len()]);
    asked.capture(rest).or_else(|| is_place.then_some(rest)).map(|query| (site, query))
}

/// "Go to YouTube and search for cats".
fn after_opening(request: &str) -> Option<(&str, &str)> {
    let link = pattern!(r"(?i)\s*,?\s+(?:and\s+then|and|then|y\s+luego|y|luego)\s+").find(request)?;
    let site = site_to_open(&request[..link.start]).filter(|site| websites::has_results(site))?;
    Some((site, searched(&request[link.end..])?))
}

fn searched(request: &str) -> Option<&str> {
    pattern!(r"(?i)^(?:search(?:\s+for)?|look\s+up|look\s+for|busca|buscar)\s+(\S.*)$").capture(request)
}

fn site_to_open(request: &str) -> Option<&str> {
    pattern!(r"(?i)^(?:open(?:\s+up)?|go\s+to|visit|abre|abrir|ve\s+a|entra\s+en)\s+(\S.*)$").capture(request)
}
