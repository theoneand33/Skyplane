//! Requests to stop watching for something.

use super::courtesy::without_politeness;
use crate::text::{fold_words, patterns};

/// What the user can say to end it, in English and Spanish.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Ending {
    All,
    /// The words that name one of them, folded.
    About(String),
}

pub(crate) fn ending(text: &str) -> Option<Ending> {
    let forms = patterns![
        r"(?i)^(?:stop|quit|cancel)\s+(?:watching|monitoring)(?:\s+(.+))?$",
        r"(?i)^(?:deja|para|dejar|parar)\s+de\s+(?:vigilar|monitorizar|monitorear)(?:\s+(.+))?$"
    ];
    let text = without_politeness(text);
    let form = forms.iter().find(|form| form.find(&text).is_some())?;
    const EVERYTHING: &[&str] =
        &["it", "that", "this", "for it", "for that", "for this", "everything", "all", "all of it", "now", "eso", "esto", "todo"];
    let named = form.capture(&text).map(fold_words).filter(|named| !EVERYTHING.contains(&named.as_str()));
    Some(named.map_or(Ending::All, Ending::About))
}

impl Ending {
    /// `known` is everything that was said about a watch.
    pub(crate) fn is_about(&self, known: &str) -> bool {
        const FILLERS: &[&str] =
            &["for", "the", "my", "this", "that", "to", "of", "a", "an", "el", "la", "los", "las", "mi", "de"];
        let Self::About(named) = self else { return true };
        let known = fold_words(known);
        let mut words = named.split(' ').filter(|word| !FILLERS.contains(word)).peekable();
        words.peek().is_some() && words.all(|word| known.split(' ').any(|known| known == word))
    }
}

#[test]
fn only_words_that_end_a_watch_are_taken_for_that() {
    let about = |words: &str| Some(Ending::About(words.into()));
    for (text, expected) in [
        ("Hey Skyplane, stop watching", Some(Ending::All)),
        ("stop watching that, please", Some(Ending::All)),
        ("Deja de vigilar", Some(Ending::All)),
        ("stop watching the download", about("the download")),
        ("para de vigilar la descarga", about("la descarga")),
        ("watch this video", None),
        ("stop", None),
    ] {
        assert_eq!(ending(text), expected, "{text}");
    }
    let watch = "the download of ubuntu.iso in Firefox has finished Avísame cuando termine la descarga";
    for (words, is_about) in
        [("the download", true), ("la descarga", true), ("ubuntu iso", true), ("netflix", false), ("the", false)]
    {
        assert_eq!(Ending::About(words.into()).is_about(watch), is_about, "{words}");
    }
}
