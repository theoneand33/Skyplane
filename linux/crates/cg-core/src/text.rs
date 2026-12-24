//! Text folding and regular expressions with the semantics the Swift classifiers were written for.

use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

/// Lower-cases and removes accents: "Señálame" becomes "senalame".
pub fn fold(text: &str) -> String {
    text.nfd().filter(|c| !is_combining_mark(*c)).flat_map(char::to_lowercase).nfc().collect()
}

/// [`fold`], with every run of punctuation and spaces turned into one space.
pub fn fold_words(text: &str) -> String {
    fold(text).split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

/// Collapses every run of whitespace to one space and trims the ends.
pub fn collapse_spaces(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The first of `terms` that [`fold_words`] output holds as whole words.
pub fn find_term<'t>(folded: &str, terms: &[&'t str]) -> Option<&'t str> {
    let padded = format!(" {folded} ");
    terms.iter().find(|term| padded.contains(&format!(" {term} "))).copied()
}

pub fn contains_term(folded: &str, terms: &[&str]) -> bool {
    find_term(folded, terms).is_some()
}

/// Folds a short spoken reply for the phrase classifiers: straight apostrophes, no hyphens, no
/// punctuation around it and single spaces. "Uh-huh!" becomes "uh huh".
pub fn fold_reply(text: &str) -> String {
    let text = fold(text).replace('’', "'").replace('-', " ");
    collapse_spaces(text.trim_matches(|c: char| !c.is_alphanumeric()))
}

/// The words of a [`fold_reply`] result; "don't" stays one word.
pub fn reply_words(reply: &str) -> Vec<&str> {
    reply.split(|c: char| !c.is_alphanumeric() && c != '\'').filter(|w| !w.is_empty()).collect()
}

/// Whether `phrase` occurs in `text` without touching other letters or digits.
pub fn contains_phrase(text: &str, phrase: &str) -> bool {
    let in_word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    text.match_indices(phrase)
        .any(|(at, _)| !in_word(text[..at].chars().next_back()) && !in_word(text[at + phrase.len()..].chars().next()))
}

/// A regular expression with look-around.
///
/// The engine gives up on inputs that backtrack too much. Every pattern here either blocks
/// something or recognises a command, so [`Pattern::is_match`] reports such an input as a match
/// (it is blocked) and [`Pattern::find`] reports nothing (no command is recognised).
pub struct Pattern(fancy_regex::Regex);

impl Pattern {
    /// Compiles a pattern that is part of the program; a broken one is a bug caught by the tests.
    pub fn new(pattern: &str) -> Self {
        Self(fancy_regex::Regex::new(pattern).unwrap_or_else(|e| panic!("bad pattern {pattern}: {e}")))
    }

    pub fn is_match(&self, text: &str) -> bool {
        self.0.is_match(text).unwrap_or(true)
    }

    /// Byte range of the first match.
    pub fn find(&self, text: &str) -> Option<std::ops::Range<usize>> {
        self.0.find(text).ok().flatten().map(|m| m.range())
    }

    /// The first capture group of the first match.
    pub fn capture<'t>(&self, text: &'t str) -> Option<&'t str> {
        self.0.captures(text).ok().flatten()?.get(1).map(|m| m.as_str())
    }

    /// `text` without the first match.
    pub fn strip<'t>(&self, text: &'t str) -> std::borrow::Cow<'t, str> {
        match self.find(text) {
            Some(range) => format!("{}{}", &text[..range.start], &text[range.end..]).into(),
            None => text.into(),
        }
    }
}

/// A [`Pattern`] compiled once, on first use.
macro_rules! pattern {
    ($source:expr) => {{
        static PATTERN: std::sync::LazyLock<$crate::text::Pattern> =
            std::sync::LazyLock::new(|| $crate::text::Pattern::new($source));
        &*PATTERN
    }};
}
/// A list of [`Pattern`]s compiled once, on first use.
macro_rules! patterns {
    ($($source:expr),+ $(,)?) => {{
        static PATTERNS: std::sync::LazyLock<Vec<$crate::text::Pattern>> =
            std::sync::LazyLock::new(|| vec![$($crate::text::Pattern::new($source)),+]);
        &*PATTERNS
    }};
}
pub(crate) use {pattern, patterns};

/// A line of a window's outline must not be able to pretend to be several.
pub fn one_line(text: &str, limit: usize) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").replace('"', "'").chars().take(limit).collect()
}

const MAX_VALUE: usize = 50;

/// How the outline of a window gives what a field has in it, or its beginning.
pub fn shown_value(text: &str) -> String {
    format!("val=\"{}\"", one_line(text, MAX_VALUE))
}

/// The same, unless there could be more in the field than is shown.
pub fn whole_value(text: &str) -> Option<String> {
    (one_line(text, MAX_VALUE).chars().count() < MAX_VALUE).then(|| shown_value(text))
}
