//! Splits "click Search, type quarterly report and press Enter" into its steps, if every one of them is clear.

use super::{
    DesktopRequest, Openable, Opening, Shortcut, breaks_off, has_several_sentences, is_unfinished, parse, plain, trim_outer,
    website, without_quotes, without_request,
};
use crate::text::{contains_term, fold_words, pattern, patterns};

/// More than this is a task to think about.
const MAX_STEPS: usize = 8;

/// One step or several, in the order in which they were said. `None` if any part of `input` needs the model.
pub fn steps(input: &str) -> Option<Vec<DesktopRequest>> {
    if breaks_off(input) {
        return None;
    }
    let said = plain(input)?;
    let text = without_request(&said);
    let mut steps = split(&text, MAX_STEPS)?;
    // The address may be meant for that application, and not for the default browser.
    let is_website = |step: &DesktopRequest| match step {
        DesktopRequest::SearchWebsite(_) => true,
        DesktopRequest::Open(Opening { what: Openable::Named(name), .. }) => website(name).is_some(),
        DesktopRequest::Open(Opening { what, .. }) => matches!(what, Openable::Website(_)),
        _ => false,
    };
    let is_app = |step: &DesktopRequest| matches!(step, DesktopRequest::Open(_)) && !is_website(step);
    if steps.iter().skip_while(|step| !is_app(step)).any(is_website) {
        steps = vec![step(&text)?];
    }
    // The end can belong to the text or to the request: "type yes please" and "could you type hello?"
    let ends_politely = || pattern!(r#"(?i)\b(?:please|por\s+favor)\W*$"#).is_match(input);
    let is_question = || said != text && ends_with_mark(input) == Some('?');
    if matches!(steps.last(), Some(DesktopRequest::Type { .. })) && (ends_politely() || is_question()) {
        return None;
    }
    // At the end of a text these belong to it, while a full stop is put there by the speech recognition.
    if let (Some(DesktopRequest::Type { text }), Some(end)) = (steps.last_mut(), ends_with_mark(input)) {
        text.push(end);
    }
    if steps.len() > 1 {
        const CONDITIONS: &[&str] = &["if", "when", "unless", "until", "si", "cuando", "hasta que", "a menos que"];
        if contains_term(&fold_words(&text), CONDITIONS) {
            return None;
        }
        let parts = |step| match step {
            DesktopRequest::FindInPage { query } => {
                vec![DesktopRequest::Shortcut(Shortcut::Find), DesktopRequest::Type { text: query }]
            }
            step => vec![step],
        };
        steps = steps.into_iter().flat_map(parts).collect();
    }
    // Which window is in front, and what plays, is known only once the steps before are done.
    if steps.len() > 1 && steps.iter().any(|step| matches!(step, DesktopRequest::Control(_))) {
        return None;
    }
    // What is opened first and what comes then is for the model to join, unless all of it is here.
    let is_last = |at: usize| at + 1 == steps.len();
    let goes_on = |step: &DesktopRequest| matches!(step, DesktopRequest::Open(opening) if opening.goes_on);
    (!steps.iter().enumerate().any(|(at, step)| goes_on(step) && !is_last(at))).then_some(steps)
}

/// Whether the user has said all of an instruction that needs no model. A text to type or to search for can always go
/// on, and so can "mute" with "my microphone" or "close the window" with "on the left".
pub fn is_whole(input: &str) -> bool {
    let is_open = |last: &DesktopRequest| {
        matches!(
            last,
            DesktopRequest::Type { .. }
                | DesktopRequest::FindInPage { .. }
                | DesktopRequest::SearchWebsite(_)
                | DesktopRequest::Control(_)
        )
    };
    !is_unfinished(input) && steps(input).is_some_and(|steps| steps.last().is_some_and(|last| !is_open(last)))
}

/// The shortest beginning that is a step counts, if the rest consists of steps as well. A name such as "Save
/// and Close" is not split that way, because "Close" alone is none.
fn split(text: &str, left: usize) -> Option<Vec<DesktopRequest>> {
    let text = trim_outer(text);
    let mut from = 0;
    while left > 1
        && let Some(link) = next_link(&text[from..])
    {
        let (first, rest) = (&text[..from + link.start], &text[from + link.end..]);
        let is_order =
            pattern!(r#"(?i)\b(?:then|after\s+that|luego|despu[eé]s|entonces)\s+$"#).is_match(&text[..from + link.end]);
        if (is_order || begins_with_verb(rest))
            && let Some(first) = step(first)
            && let Some(rest) = split(rest, left - 1)
        {
            return Some([vec![first], rest].concat());
        }
        from += link.end;
    }
    step(text).map(|step| vec![step])
}

/// Where one step can end and the next begin.
fn next_link(text: &str) -> Option<std::ops::Range<usize>> {
    pattern!(
        r#"(?i)\s*[,;.]?\s+(?:and\s+then|then|after\s+that|and|y\s+luego|y\s+despu[eé]s|y\s+entonces|luego|despu[eé]s|entonces|y)\s+|\s*[,;]\s+|\.\s+"#
    )
    .find(text)
}

/// Whether it can only be the next thing to do, and not the rest of a name or a text, such as "down" or "copy".
fn begins_with_verb(rest: &str) -> bool {
    pattern!(
        r#"(?i)^(?:please\s+|por\s+favor\s+)?(?:click|tap|press|hit|type|scroll|open|launch|switch\s+to|go\s+to|select\s+all|haz\s+cli[ck]|haz\s+scroll|clica|clickea|pulsa|presiona|teclea|abre|lanza|ve\s+a|selecciona\s+todo)\b"#
    )
    .is_match(rest)
}

fn step(text: &str) -> Option<DesktopRequest> {
    literal(text).map(|text| DesktopRequest::Type { text }).or_else(|| parse(text))
}

/// What "type" is followed by, if it is the text itself and does not describe one.
fn literal(request: &str) -> Option<String> {
    let said = patterns![r#"(?i)^(?:type|teclea)\s+(\S.*)$"#].iter().find_map(|form| form.capture(trim_outer(request)))?;
    let text = without_quotes(said);
    if text != said {
        return Some(text.to_owned());
    }
    // "Type hello and send" is more than a text, and in half of a quotation the rest is missing.
    // "John's email" is most likely not the text itself either.
    if next_link(said).is_some()
        || pattern!(r"\w['’]s\b").is_match(said)
        || has_several_sentences(said)
        || said.contains(['"', '“', '”'])
    {
        return None;
    }
    const DESCRIBING: &[&str] = &[
        "a",
        "an",
        "the",
        "my",
        "your",
        "his",
        "her",
        "their",
        "our",
        "this",
        "that",
        "these",
        "those",
        "it",
        "something",
        "some",
        "what",
        "whatever",
        "how",
        "why",
        "about",
        "un",
        "una",
        "el",
        "la",
        "los",
        "las",
        "mi",
        "mis",
        "su",
        "sus",
        "esto",
        "eso",
        "algo",
        "lo",
        "que",
        "sobre",
        // "Type out hello", but also "type out of office".
        "out",
        "up",
        "in",
        "into",
        "en",
        "as",
        "saying",
        "again",
        "every",
        "each",
        "twice",
        "times",
        "veces",
        "please",
        "caps",
        "uppercase",
        "lowercase",
        "capital",
        "capitals",
        "mark",
        "comma",
        "period",
        "colon",
        "dash",
        "emoji",
        "quote",
        "quotes",
        "mayusculas",
        "minusculas",
        "coma",
        "punto",
        "instead",
        "next",
        "above",
        "below",
        "under",
        "underneath",
        "after",
        "before",
        "debajo",
        "encima",
        "en vez",
        "more",
        "anything",
        "nothing",
        "everything",
        "both",
        "all",
        "random",
        "number",
        "slowly",
        "slower",
        "fast",
        "faster",
        "mas",
        "nada",
        "todo",
        "rapido",
        "despacio",
        "plus",
        "minus",
        "date",
        "time",
        "today",
        "tomorrow",
        "yesterday",
        "fecha",
        "hora",
        "hoy",
        "word",
        "words",
        "sentence",
        "sentences",
        "paragraph",
        "paragraphs",
        "palabra",
        "palabras",
        "frase",
        "frases",
        "parrafo",
        "parrafos",
    ];
    (!contains_term(&fold_words(said), DESCRIBING)).then(|| said.to_owned())
}

fn ends_with_mark(input: &str) -> Option<char> {
    input.trim_end().chars().next_back().filter(|last| ['!', '?'].contains(last))
}
