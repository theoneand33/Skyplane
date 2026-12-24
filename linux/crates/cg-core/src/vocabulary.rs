//! The user's own words: names, addresses and titles that speech recognition does not know.
//!
//! No voice model gets them all right, and some take no hints, so what was heard is put right here, by its
//! letters and its sound. That only touches what can hardly mean anything else. The rest is left to the model,
//! which is told the words and sees the screen.

use crate::assistant::is_command;
use crate::desktop_request::without_politeness;
use crate::engine::goes_on;
use crate::memory::{MemoryError, MemoryScope, MemoryStore, Note};
use crate::routines::is_free;
use crate::text::{fold, fold_words, pattern, patterns};
use std::ops::Range;

const MAX_LENGTH: usize = 60;
const MAX_WORDS: usize = 5;
/// A shorter mishearing would be a part of too much else.
const MIN_HEARD: usize = 3;
/// Letters from which "github" is certainly GitHub, but "it" is not IT.
const MIN_SAME: usize = 5;
/// Letters from which several words that together spell or sound like a word are hardly meant themselves, as "just
/// in" is for Justin.
const MIN_JOINED: usize = 7;
/// The most words that one word of the user's can be heard as.
const MAX_PIECES: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Word {
    /// As the user writes it.
    pub text: String,
    /// What it was heard as, folded. This always stands for the word.
    pub heard: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum VocabularyError {
    #[error("“{0}” is not a name, an address or a title of up to five words.")]
    NoWord(String),
    #[error("“{0}” is too short, or means something to Skyplane already.")]
    NoMishearing(String),
    #[error(transparent)]
    Memory(#[from] MemoryError),
}

impl Word {
    /// `heard` holds what it is misheard as, separated by commas.
    pub fn new(text: &str, heard: &str) -> Result<Self, VocabularyError> {
        let text = trimmed(text);
        // Anything else could be a control token of a voice model, which would refuse every sentence.
        let is_word = text.chars().any(char::is_alphabetic)
            && text.chars().all(|c| c.is_alphanumeric() || " .-'’&+#_".contains(c))
            && text.chars().count() <= MAX_LENGTH
            && text.split_whitespace().count() <= MAX_WORDS;
        if !is_word {
            return Err(VocabularyError::NoWord(text.to_owned()));
        }
        let mut mishearings = Vec::new();
        for phrase in heard.split(',').map(fold_words).filter(|phrase| !phrase.is_empty()) {
            if letters(&phrase) < MIN_HEARD || !is_free(&phrase) || goes_on(&phrase) || is_command(&phrase) {
                return Err(VocabularyError::NoMishearing(phrase));
            }
            if !mishearings.contains(&phrase) {
                mishearings.push(phrase);
            }
        }
        Ok(Self { text: text.to_owned(), heard: mishearings })
    }

    /// `None` if the note holds no word.
    pub fn read(note: &Note) -> Option<Self> {
        let heard = note.content.split(", ").filter(|phrase| !phrase.is_empty()).map(str::to_owned).collect();
        (note.scope == MemoryScope::Vocabulary).then(|| Self { text: note.key.clone(), heard })
    }

    /// Takes the place of the same word in another spelling, and takes over its mishearings from other words.
    pub fn save(&self, memory: &MemoryStore) -> Result<(), VocabularyError> {
        memory.upsert_note(MemoryScope::Vocabulary, &self.text, &self.heard.join(", "))?;
        for note in memory.notes(Some(MemoryScope::Vocabulary))?.iter().filter(|note| note.key != self.text) {
            let Some(mut other) = Self::read(note) else { continue };
            let before = other.heard.len();
            other.heard.retain(|phrase| !self.heard.contains(phrase));
            if self.is_same(&other) {
                memory.forget_note(&note.id)?;
            } else if other.heard.len() < before {
                memory.upsert_note(MemoryScope::Vocabulary, &other.text, &other.heard.join(", "))?;
            }
        }
        Ok(())
    }

    /// Whether both are one word, apart from capitals and accents. C# and C++ are two.
    pub fn is_same(&self, other: &Self) -> bool {
        fold(&self.text) == fold(&other.text)
    }
}

/// The user's words, the latest first.
pub fn all(memory: &MemoryStore) -> Result<Vec<Word>, MemoryError> {
    Ok(memory.notes(Some(MemoryScope::Vocabulary))?.iter().filter_map(Word::read).collect())
}

/// Adds `word` to what is known of it.
pub fn teach(memory: &MemoryStore, word: Word) -> Result<Word, VocabularyError> {
    let mut word = word;
    if let Some(known) = known(memory, &word)? {
        let new = known.heard.into_iter().filter(|phrase| !word.heard.contains(phrase)).collect::<Vec<_>>();
        word.heard.extend(new);
    }
    word.save(memory)?;
    Ok(word)
}

/// Learns a word that the user did not teach. One that is known stays as the user wants it.
pub fn pick_up(memory: &MemoryStore, text: &str) -> Result<(), VocabularyError> {
    let word = Word::new(text, "")?;
    if known(memory, &word)?.is_none() {
        word.save(memory)?;
    }
    Ok(())
}

fn known(memory: &MemoryStore, word: &Word) -> Result<Option<Word>, MemoryError> {
    Ok(all(memory)?.into_iter().find(|known| known.is_same(word)))
}

/// The word that the user wants to teach with `text`, in English or Spanish. `None` if it asks for something else.
pub fn parse(text: &str) -> Option<Word> {
    let text = without_politeness(text);
    let new = patterns![
        r"(?i)^learn\s+the\s+(?:word|name|term|domain)\s+(?!(?:of|for|from|in|on|and|that)\s)(.+)$",
        r"(?i)^add\s+(.+?)\s+to\s+(?:my|the|your)\s+vocabulary$",
        r"(?i)^aprende(?:te)?\s+(?:la\s+palabra|el\s+nombre|el\s+t[eé]rmino|el\s+dominio)\s+(?!(?:del?|en|para|que|y)\s)(.+)$",
        r"(?i)^(?:a[ñn]ade|agrega)\s+(.+?)\s+a\s+(?:mi|tu|el)\s+vocabulario$"
    ];
    if let Some(word) = new.iter().find_map(|form| form.capture(&text)) {
        return Word::new(word, "").ok();
    }
    let misheard =
        pattern!(r"(?i)^(?:when(?:ever)?\s+(?:i\s+say|you\s+hear)|cuando\s+(?:yo\s+)?(?:digo|diga|oigas|escuches))\s+(.+)$");
    let meaning = pattern!(r"(?i),?\s+(?:i\s+mean|quiero\s+decir|me\s+refiero\s+a)\s+");
    let rest = misheard.capture(&text)?;
    let at = meaning.find(rest)?;
    Word::new(&rest[at.end..], &rest[..at.start].replace(',', " ")).ok()
}

fn trimmed(text: &str) -> &str {
    text.trim_matches(|c: char| c.is_whitespace() || ".,;:!?¿¡\"'“”‘’«»".contains(c))
}

/// Whether speech recognition can have written `said` for `name`, which is all that `said` can be here. So this is
/// less strict than [`correct`], but "nodes" are still no Notes.
pub fn sounds_like(said: &str, name: &str) -> bool {
    let [said, name] = [said, name].map(|text| spelled(&pieces(text)));
    let (shorter, longer) = (letters(&said).min(letters(&name)), letters(&said).max(letters(&name)));
    shorter >= MIN_SAME && (said == name || (longer >= MIN_JOINED && sound(&said) == sound(&name)))
}

/// `text` with the user's words as they write them. One that teaches a word stays, or a wrong one could not be
/// put right by voice.
pub fn correct(text: &str, words: &[Word]) -> String {
    if words.is_empty() || parse(text).is_some() {
        return text.to_owned();
    }
    let words: Vec<_> = words.iter().map(Known::new).collect();
    let pieces = pieces(text);
    let (mut corrected, mut copied, mut at) = (String::new(), 0, 0);
    while at < pieces.len() {
        let Some((length, word)) = find(text, &pieces[at..], &words) else {
            at += 1;
            continue;
        };
        let range = pieces[at].range.start..pieces[at + length - 1].range.end;
        corrected.push_str(&text[copied..range.start]);
        corrected.push_str(word.unwrap_or(&text[range.clone()]));
        copied = range.end;
        at += length;
    }
    corrected + &text[copied..]
}

/// A word with what it is compared by.
struct Known<'w> {
    word: &'w Word,
    /// How many pieces it has itself.
    pieces: usize,
    spelled: String,
    sound: String,
    heard: Vec<String>,
}

impl<'w> Known<'w> {
    fn new(word: &'w Word) -> Self {
        let own = pieces(&word.text);
        let spelled = spelled(&own);
        let heard = word.heard.iter().map(|phrase| self::spelled(&pieces(phrase))).collect();
        Self { word, pieces: own.len(), sound: sound(&spelled), spelled, heard }
    }
}

/// How many of the pieces are one of the words, and what to write instead, if anything.
fn find<'w>(text: &str, pieces: &[Piece], words: &[Known<'w>]) -> Option<(usize, Option<&'w str>)> {
    let joined = 1 + pieces.windows(2).take(MAX_PIECES - 1).take_while(|pair| pair[1].goes_on).count();
    let spellings: Vec<_> = (1..=joined).map(|length| (length, spelled(&pieces[..length]))).collect();
    // Of "skyplane" and "skyplane dot dev" the longer one is meant.
    for (length, said) in spellings.iter().rev() {
        if let Some(known) = words.iter().find(|known| known.heard.contains(said)) {
            return Some((*length, Some(&known.word.text)));
        }
    }
    let is_long = |length: usize, letters: usize| letters >= if length > 1 { MIN_JOINED } else { MIN_SAME };
    for (length, said) in spellings.iter().rev().filter(|(length, said)| is_long(*length, letters(said))) {
        if let Some(known) = words.iter().find(|known| known.spelled == *said) {
            let written = &text[pieces[0].range.start..pieces[length - 1].range.end];
            return Some((*length, (!is_fine(written, &known.word.text)).then_some(&*known.word.text)));
        }
    }
    // A name that nobody knows is written as several words: "cooper netties". A single word can be another name,
    // Christine for Christian, and an address that only sounds the same can be anyone's.
    for (length, said) in spellings.iter().rev().filter(|(_, said)| letters(said) >= MIN_JOINED && !said.contains('.')) {
        let sound_of_all = sound(said);
        let found = words
            .iter()
            .find(|known| *length > known.pieces && letters(&known.spelled) >= MIN_JOINED && known.sound == sound_of_all);
        // The "a" in "a Alejandro" gets lost in the sound, but it is no part of the name.
        let is_whole = || [&pieces[1..*length], &pieces[..length - 1]].iter().all(|part| sound(&spelled(part)) != sound_of_all);
        if let Some(known) = found.filter(|_| is_whole()) {
            return Some((*length, Some(&known.word.text)));
        }
    }
    None
}

/// Whether `written` differs from `word` only in accents and in capitals that mean nothing: "a notion" is not the application
/// Notion, and "resume" no Résumé.
fn is_fine(written: &str, word: &str) -> bool {
    let starts = |at: usize| !word[..at].chars().next_back().is_some_and(char::is_alphanumeric);
    fold(written) == fold(word) && word.char_indices().all(|(at, c)| !c.is_uppercase() || starts(at))
}

/// One word of a text with the symbols after or within it, as in "C++", or the dot within an address.
struct Piece {
    range: Range<usize>,
    folded: String,
    /// Whether nothing but a space or a hyphen is between it and the piece before it.
    goes_on: bool,
}

fn pieces(text: &str) -> Vec<Piece> {
    let mut pieces: Vec<Piece> = Vec::new();
    let mut rest = text.char_indices().peekable();
    while let Some((start, first)) = rest.next() {
        let is_dot = first == '.'
            && pieces.last().is_some_and(|before| before.range.end == start && before.folded != ".")
            && rest.peek().is_some_and(|(_, next)| next.is_alphanumeric());
        if !is_dot && !first.is_alphanumeric() {
            continue;
        }
        let mut end = start + first.len_utf8();
        while let Some((at, c)) = rest.next_if(|(_, c)| !is_dot && (c.is_alphanumeric() || "+#&".contains(*c))) {
            end = at + c.len_utf8();
        }
        let gap = &text[pieces.last().map_or(0, |before| before.range.end)..start];
        let goes_on = !pieces.is_empty() && gap.chars().all(|c| c.is_whitespace() || "-'’_".contains(c));
        // An address is said as "example dot com".
        let folded = Some(fold(&text[start..end])).filter(|word| !matches!(&**word, "dot" | "punto"));
        pieces.push(Piece { range: start..end, folded: folded.unwrap_or_else(|| ".".into()), goes_on });
    }
    pieces
}

fn spelled(pieces: &[Piece]) -> String {
    pieces.iter().map(|piece| piece.folded.as_str()).collect()
}

fn letters(text: &str) -> usize {
    text.chars().filter(|c| c.is_alphanumeric()).count()
}

/// What English and Spanish spellings of the same sound have in common. Of vowels in a row the first
/// counts, as an open, a front or a back one: "request" is not Raycast. Consonants that differ only in the voice
/// are the same, such as b and p.
fn sound(spelled: &str) -> String {
    let is_vowel = |c: char| "aeiouwy".contains(c);
    let without_silent_e = |part: &str| match part.strip_suffix('e') {
        Some(begin) if begin.len() > 2 && !begin.ends_with(is_vowel) => begin.to_owned(),
        _ => part.to_owned(),
    };
    let mut text = spelled.split('.').map(without_silent_e).collect::<Vec<_>>().join(".");
    // The capital is the sound of "sh", which no folded text has.
    for (letters, sound) in
        [("chr", "kr"), ("sch", "sk"), ("tch", "S"), ("ch", "S"), ("sh", "S"), ("ph", "f"), ("qu", "k"), ("x", "ks")]
    {
        text = text.replace(letters, sound);
    }
    let (mut sound, mut after_vowel) = (String::new(), false);
    let mut rest = text.chars().peekable();
    while let Some(c) = rest.next() {
        let common = match c {
            'h' => continue,
            'c' if rest.peek().is_some_and(|next| "eiy".contains(*next)) => 's',
            'c' | 'g' | 'q' => 'k',
            'b' => 'p',
            'd' => 't',
            'v' => 'f',
            'z' => 's',
            'j' => 'S',
            'e' | 'i' | 'y' => 'i',
            'o' | 'u' | 'w' => 'u',
            c => c,
        };
        if !(after_vowel && is_vowel(c)) && (!sound.ends_with(common) || c.is_numeric()) {
            sound.push(common);
        }
        after_vowel = is_vowel(c);
    }
    sound
}
