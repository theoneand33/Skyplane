//! What the user can say to teach a routine or a word, in English and Spanish.

use super::courtesy::without_politeness;
use crate::text::{pattern, patterns};

/// What is asked about a routine.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    /// The next instructions are the steps of a new one. It may have its name already.
    Teach(Option<String>),
    Save(Option<String>),
    /// Gives up the one that is being taught.
    Discard,
}

pub fn about_routine(text: &str) -> Option<Request> {
    let text = without_politeness(text);
    let teach = patterns![
        r"(?i)^(?:(?:let\s+me\s+|i(?:['’]ll|\s+will|\s+want\s+to)\s+)?teach(?:\s+you)?|learn|record|create)\s+(?:a\s+)?(?:new\s+)?routine(?:\s+(?:called|named)\s+(.+))?$",
        r"(?i)^(?:(?:te\s+)?(?:voy\s+a\s+|quiero\s+)?ense[ñn](?:o|ar|arte)|aprende|graba|crea)\s+(?:una\s+)?(?:nueva\s+)?rutina(?:\s+llamada\s+(.+))?$"
    ];
    let save = patterns![
        r"(?i)^save\s+(?:(?:the|this|that|my)\s+)?routine(?:\s+(?:as|called|named)\s+(.+))?$",
        r"(?i)^save\s+(?:(?:this|that|it)\s+)?as\s+(?:a\s+|the\s+)?routine(?:\s+(?:called|named))?(?:\s+(.+))?$",
        r"(?i)^gu[aá]rda(?:r|l[ao])?\s+(?:(?:la|esta)\s+)?rutina(?:\s+como\s+(.+))?$",
        r"(?i)^gu[aá]rda(?:r|l[ao])?\s+(?:(?:esto|eso)\s+)?como\s+(?:una\s+)?rutina(?:\s+llamada)?(?:\s+(.+))?$"
    ];
    let discard = patterns![
        r"(?i)^(?:cancel|discard|forget)\s+(?:(?:the|this|that)\s+)?routine$",
        r"(?i)^(?:cancela|descarta|olvida)r?\s+(?:(?:la|esta)\s+)?rutina$"
    ];
    let name = |form: &crate::text::Pattern| {
        let name = form.capture(&text)?.trim_matches(|c: char| !c.is_alphanumeric());
        (!name.is_empty()).then(|| name.to_owned())
    };
    let find = |forms: &'static [crate::text::Pattern]| forms.iter().find(|form| form.find(&text).is_some());
    if let Some(form) = find(teach) {
        return Some(Request::Teach(name(form)));
    }
    if let Some(form) = find(save) {
        return Some(Request::Save(name(form)));
    }
    find(discard).map(|_| Request::Discard)
}

const MAX_LENGTH: usize = 60;
const MAX_WORDS: usize = 5;

/// `text` without the marks around it, if it has the shape of a name, an address or a title.
pub(crate) fn as_word(text: &str) -> Option<&str> {
    let text = text.trim_matches(|c: char| c.is_whitespace() || ".,;:!?¿¡\"'“”‘’«»".contains(c));
    // Anything else could be a control token of a voice model, which would refuse every sentence.
    let is_word = text.chars().any(char::is_alphabetic)
        && text.chars().all(|c| c.is_alphanumeric() || " .-'’&+#_".contains(c))
        && text.chars().count() <= MAX_LENGTH
        && text.split_whitespace().count() <= MAX_WORDS;
    is_word.then_some(text)
}

/// The word that `text` teaches, and what it is misheard as, which nobody has checked.
pub(crate) fn taught_word(text: &str) -> Option<(String, String)> {
    let (word, heard) = taught(text)?;
    Some((as_word(&word)?.to_owned(), heard))
}

fn taught(text: &str) -> Option<(String, String)> {
    let text = without_politeness(text);
    let new = patterns![
        r"(?i)^learn\s+the\s+(?:word|name|term|domain)\s+(?!(?:of|for|from|in|on|and|that)\s)(.+)$",
        r"(?i)^add\s+(.+?)\s+to\s+(?:my|the|your)\s+vocabulary$",
        r"(?i)^aprende(?:te)?\s+(?:la\s+palabra|el\s+nombre|el\s+t[eé]rmino|el\s+dominio)\s+(?!(?:del?|en|para|que|y)\s)(.+)$",
        r"(?i)^(?:a[ñn]ade|agrega)\s+(.+?)\s+a\s+(?:mi|tu|el)\s+vocabulario$"
    ];
    if let Some(word) = new.iter().find_map(|form| form.capture(&text)) {
        return Some((word.to_owned(), String::new()));
    }
    let misheard =
        pattern!(r"(?i)^(?:when(?:ever)?\s+(?:i\s+say|you\s+hear)|cuando\s+(?:yo\s+)?(?:digo|diga|oigas|escuches))\s+(.+)$");
    let meaning = pattern!(r"(?i),?\s+(?:i\s+mean|quiero\s+decir|me\s+refiero\s+a)\s+");
    let rest = misheard.capture(&text)?;
    let at = meaning.find(rest)?;
    Some((rest[at.end..].to_owned(), rest[..at.start].replace(',', " ")))
}
