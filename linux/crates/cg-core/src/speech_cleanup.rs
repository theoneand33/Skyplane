//! Leaves out of an instruction what the user said without meaning it: sounds such as "um", and words that they
//! took back in the same breath, as in "open Firefox, no wait, Chrome". In English and Spanish.
//!
//! Only what can hardly mean anything else is changed here. The rest stays as it was said and is left to the
//! model, which is told about it.

use crate::phrases::teaching::taught_word;
use crate::text::{fold, pattern};

/// They mean nothing in any language that is likely to be spoken here. Letters said longer count once.
const SOUNDS: &[&str] = &["uh", "uhm", "erm", "ah", "eh", "hm"];
/// Around these, "um" is no German or Portuguese word. Those languages use others too, such as "show".
const ENGLISH: &[&str] = &[
    "the", "and", "to", "this", "that", "with", "you", "your", "my", "please", "it", "of", "is", "what", "how", "open", "close",
    "type", "send", "search", "find", "write", "tell", "turn", "make", "yes",
];
/// Two sounds that are an answer or an exclamation together.
const PAIRS: &[(&str, &str)] = &[("uh", "huh"), ("uh", "uh"), ("uh", "oh"), ("ah", "ha"), ("m", "hm")];
/// What comes after them is spoken about.
const NAMING: &[&str] = &["word", "say", "says", "said", "type", "write", "spell", "palabra", "escribe"];

/// Words that what they belong to comes after.
const LEADING: &[&str] = &[
    // English
    "to", "the", "a", "an", "for", "at", "in", "on", "with", "from", "of", "as", "my", "by", "into", "about", "open", "close",
    "launch", "start", "call", "email", "message", "text", "play", "click", "press", "type", "find", // Spanish
    "el", "la", "los", "las", "un", "una", "en", "con", "de", "del", "al", "para", "por", "mi", "abre", "cierra", "llama",
    "escribe", "pulsa", "busca",
];
/// Words that a place, a time or a person comes after, and not what is acted on.
const PREPOSITIONS: &[&str] =
    &["to", "for", "at", "in", "on", "with", "from", "of", "as", "by", "into", "about", "en", "con", "de", "a", "para", "por"];
const ARTICLES: &[&str] = &["the", "a", "an", "el", "la", "los", "las", "un", "una"];
const NEGATIONS: &[&str] = &["no", "not", "don't", "dont", "doesn't", "never", "without", "nunca", "jamas", "sin", "tampoco"];
/// English writes them like names, but they do not take the place of one.
const DATES: &[&str] = &[
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];
/// They stand for what was said instead of replacing it: "the meeting, I mean the one tomorrow".
const REFERENCES: &[&str] = &["one", "ones", "que", "otro", "otra"];
/// Words that something new comes after.
const LINKS: &[&str] = &["and", "then", "or", "but", "y", "o", "luego", "pero"];

/// `text` as the user meant it.
pub fn clean(text: &str) -> String {
    let mut text = without_fillers(text);
    if teaches(&text) {
        return text;
    }
    while let Some(corrected) = Correction::find(&text).and_then(|correction| correction.apply()) {
        text = corrected;
    }
    text
}

/// `text` without the sounds that fill a pause.
pub fn without_fillers(text: &str) -> String {
    if teaches(text) {
        return text.to_owned();
    }
    let words: Vec<_> = text.split_whitespace().map(Word::new).collect();
    // Without any other word, "um" is no word either.
    let is_sound = |word: &Word| word.sound == "um" || SOUNDS.contains(&&*word.sound);
    let um_is_sound = words.iter().any(|word| ENGLISH.contains(&&*word.folded)) || words.iter().all(is_sound);
    let is_filler = |at: usize| words[at].is_filler(at.checked_sub(1).map(|at| &words[at]), words.get(at + 1), um_is_sound);
    if !(0..words.len()).any(is_filler) {
        return text.to_owned();
    }
    let (mut kept, mut capital) = (Vec::<String>::new(), false);
    for (at, word) in words.iter().enumerate() {
        if !is_filler(at) {
            kept.push(if std::mem::take(&mut capital) { capitalized(word.text) } else { word.text.to_owned() });
            continue;
        }
        let Some(before) = kept.last_mut() else {
            capital |= word.core.starts_with(char::is_uppercase);
            continue;
        };
        let is_last = at + 1 == words.len();
        if before.ends_with(['.', '!', '?', '…']) {
            // It is a sentence of its own.
        } else if matches!(word.after, "." | "!" | "?") || (is_last && !matches!(word.after, "" | ",")) {
            // The sentence ends or breaks off here.
            before.truncate(before.trim_end_matches([',', '.', '!', '?', '…']).len());
            before.push_str(word.after);
        } else if !is_last && Word::new(before).is_leading() {
            // "Open, um, Firefox" has no comma of its own, but "eggs, um, bread" has.
            before.truncate(before.trim_end_matches(',').len());
        }
    }
    kept.join(" ")
}

/// Whether `text` ends where the user is about to say what they mean instead, as in "open Firefox, no wait".
pub(crate) fn awaits_correction(text: &str) -> bool {
    // An earlier one that is not certain is still there: "call Sam Monday, I mean Tuesday, no wait".
    let mut corrections = std::iter::successors(Correction::find(text), |before| Correction::find(before.rest));
    corrections.any(|correction| correction.meant.is_empty() && !correction.can_end_sentence())
}

/// What teaches a word is about the very words that would be changed.
fn teaches(text: &str) -> bool {
    taught_word(text).is_some()
}

fn capitalized(text: &str) -> String {
    let mut rest = text.chars();
    rest.next().map(|first| first.to_uppercase().chain(rest).collect()).unwrap_or_default()
}

/// Something between two spaces.
struct Word<'t> {
    text: &'t str,
    before: &'t str,
    core: &'t str,
    after: &'t str,
    folded: String,
    /// `folded`, with every letter that is said longer once.
    sound: String,
}

impl<'t> Word<'t> {
    fn new(text: &'t str) -> Self {
        let from_core = text.trim_start_matches(|c: char| !c.is_alphanumeric());
        let core = from_core.trim_end_matches(|c: char| !c.is_alphanumeric());
        // Accents stay: "ừm" is a word.
        let mut sound: Vec<char> = core.to_lowercase().chars().collect();
        sound.dedup();
        Self {
            text,
            before: &text[..text.len() - from_core.len()],
            core,
            after: &from_core[core.len()..],
            folded: fold(core),
            sound: sound.into_iter().collect(),
        }
    }

    fn is_acronym(&self) -> bool {
        self.core.chars().count() > 1 && self.core.chars().all(char::is_uppercase)
    }

    fn is_filler(&self, before: Option<&Word>, after: Option<&Word>, um_is_sound: bool) -> bool {
        // "Um" between two pauses is no word of another language either.
        let is_apart = !self.after.is_empty() && before.is_none_or(|before| !before.after.is_empty());
        let is_sound = SOUNDS.contains(&&*self.sound) || (self.sound == "um" && (um_is_sound || is_apart));
        // In quotes it is meant.
        let is_plain = self.before.is_empty() && self.after.chars().all(|c| ",.!?…-–—".contains(c));
        if !is_sound || !is_plain || self.is_acronym() {
            return false;
        }
        let is_pair = |first: &Word, second: &Word| first.after.is_empty() && PAIRS.contains(&(&*first.sound, &*second.sound));
        let is_named = |before: &Word| {
            // 100 Ah is a charge.
            let is_unit = self.sound == "ah" && before.core.ends_with(|c: char| c.is_ascii_digit());
            // "Search for um", and Ah Meng.
            let is_wanted = (before.folded == "for" && after.is_none()) || self.core.starts_with(char::is_uppercase);
            before.after.is_empty() && (NAMING.contains(&&*before.folded) || is_unit || is_wanted)
        };
        !before.is_some_and(|before| is_named(before) || is_pair(before, self))
            && !after.is_some_and(|after| is_pair(self, after))
    }

    fn is_leading(&self) -> bool {
        LEADING.contains(&&*self.folded)
    }

    fn is_number(&self) -> bool {
        self.core.contains(|c: char| c.is_ascii_digit())
    }

    /// Whether both are numbers of the same kind: 5pm is no 6, and $50 no 60.
    fn is_same_kind_of_number(&self, other: &Self) -> bool {
        let unit =
            |word: &Self| fold(word.text).chars().filter(|c| !c.is_ascii_digit() && !".,:;!?…".contains(*c)).collect::<String>();
        self.is_number() && other.is_number() && unit(self) == unit(other)
    }

    fn is_name(&self) -> bool {
        self.core.starts_with(char::is_uppercase) && self.core != "I"
    }

    fn is_date(&self) -> bool {
        DATES.contains(&&*self.folded)
    }

    fn ends_sentence(&self) -> bool {
        self.after.contains(['.', '!', '?', '…'])
    }

    fn is_quoted(&self) -> bool {
        self.text.contains(['"', '“', '”', '«', '»'])
    }
}

/// The first place where the user takes something back.
struct Correction<'t> {
    said: &'t str,
    marker: &'t str,
    /// Everything after the marker, with the pause that another marker can follow.
    rest: &'t str,
    meant: &'t str,
    /// Whether what they mean begins like a sentence, with a capital that tells nothing.
    is_sentence: bool,
}

impl<'t> Correction<'t> {
    /// Only after a pause that was written down: "there is no wait" and "what I mean" take nothing back.
    fn find(text: &'t str) -> Option<Self> {
        let marker = pattern!(
            r"(?ix)(?<=[,.;:!?…–—-])\s*(?:(?:oh|and|or|o|y)[,\s]+)?(?:
                no[,.\s]+wait | wait[,.\s]+no | no[,.\s]+sorry | sorry[,.\s]+no
                | no[,.\s]+actually | actually[,.\s]+no | actually | rather
                | (?:scratch|strike)\s+that | (?:no[,.\s]+)?i\s+mean[t]? | make\s+that(?=\s+\d)
                | no[,.\s]+espera | espera[,.\s]+no | no[,.\s]+perd[oó]n | perd[oó]n[,.\s]+no
                | (?:no[,.\s]+)?(?:quiero\s+decir|digo) | mejor\s+dicho | me\s+corrijo
            )\b"
        );
        let at = marker.find(text)?;
        let rest = &text[at.end..];
        let meant = rest.trim_start_matches(|c: char| c.is_whitespace() || ",.;:…–—-".contains(c));
        let is_sentence = rest[..rest.len() - meant.len()].contains(['.', '…']);
        Some(Self { said: &text[..at.start], marker: &text[at], rest, meant, is_sentence })
    }

    /// "Scratch that" and "actually" can end a sentence without a correction after them.
    fn can_end_sentence(&self) -> bool {
        let marker = fold(self.marker);
        ["that", "actually", "rather"].iter().any(|end| marker.ends_with(end))
    }

    /// The text with what the user means in the place of what they took back. `None` if it is not certain what that is.
    fn apply(&self) -> Option<String> {
        if self.is_sentence && self.can_end_sentence() {
            return None;
        }
        let said: Vec<_> = self.said.split_whitespace().map(Word::new).collect();
        let meant: Vec<_> = self.meant.split_whitespace().map(Word::new).collect();
        // It goes on with something else after a comma or an "and".
        let link = meant.iter().position(|word| LINKS.contains(&&*word.folded)).unwrap_or(meant.len());
        let pause = meant.iter().position(|word| !word.after.is_empty()).map_or(meant.len(), |at| at + 1);
        let (new, rest) = meant.split_at(link.min(pause));
        let first = new.first()?;
        // Either they begin again at a word they said, or they say only what comes after a word such as "to".
        let is_again = said.iter().any(|word| word.folded == first.folded);
        let start = if is_again {
            again(&said, first)?
        } else {
            let start = said[..said.len().checked_sub(1)?].iter().rposition(Word::is_leading)? + 1;
            // Of "open Gmail in Firefox" either name can be the wrong one.
            let is_alternative = |(at, word): (usize, &Word)| {
                word.is_number() || (word.is_name() && !word.is_leading() && at > 0 && !said[at - 1].ends_sentence())
            };
            if said[..start].iter().enumerate().any(is_alternative) {
                return None;
            }
            start
        };
        let (kept, old) = said.split_at(start);
        // "Don't send it, no wait, send it" takes back the "don't".
        let is_negated = kept.iter().any(|word| NEGATIONS.contains(&&*word.folded.replace('’', "'")));
        // With more or fewer words, some of the old ones may still count: "call Sam Monday, I mean Tuesday".
        let is_plain = old.len() == new.len()
            && old.iter().rev().skip(1).all(|word| word.after.is_empty())
            && !old.iter().chain(new).any(|word| word.is_quoted() || REFERENCES.contains(&&*word.folded));
        let changes: Vec<_> = old.iter().zip(new).enumerate().filter(|(_, (old, new))| old.folded != new.folded).collect();
        let [(at, (before, after))] = changes[..] else { return None };
        let is_alike = if before.is_number() || after.is_number() {
            before.is_same_kind_of_number(after)
        } else if is_again {
            !before.is_leading() && !after.is_leading()
        } else {
            // "Send it to Sam, actually Friday" adds something.
            let is_replaced = !self.can_end_sentence() && before.is_date() == after.is_date();
            is_replaced && before.is_name() && after.is_name() && !(at == 0 && self.is_sentence)
        };
        if is_negated || !is_plain || !is_alike {
            return None;
        }
        // The first word may have a capital only because a sentence began with it.
        let keeps_first = is_again && new.len() > 1;
        let (before, new) = if keeps_first { (&said[..=start], &new[1..]) } else { (kept, new) };
        Some(before.iter().chain(new).chain(rest).map(|word| word.text).collect::<Vec<_>>().join(" "))
    }
}

/// Where the user begins again with `first`. `None` if that can be in more than one place.
fn again(said: &[Word], first: &Word) -> Option<usize> {
    let mut places = said.iter().enumerate().filter(|(_, word)| word.folded == first.folded).map(|(at, _)| at);
    let (at, None) = (places.next()?, places.next()) else { return None };
    // In "copy photos to the desktop, I mean the videos" it is not the desktop that is wrong.
    let is_article = ARTICLES.contains(&&*first.folded);
    let is_after_preposition = at > 0 && PREPOSITIONS.contains(&&*said[at - 1].folded);
    (!(is_article && is_after_preposition)).then_some(at)
}
