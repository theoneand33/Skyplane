//! Recognises a request to open an application or a website, alone or as the first of two steps.
//!
//! It only reads the words. Whether an application has the name is for the desktop to say.

use super::websites::{self, Website};
use super::{searching, trim_outer, without_quotes};
use crate::text::{Pattern, contains_term, fold_words, pattern};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opening {
    pub what: Openable,
    /// The user asked for more, which the model does once this is open.
    pub goes_on: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Openable {
    /// "Open X": an application or a website, as the user called it.
    Named(String),
    /// "Switch to X": an application, as the user called it.
    App(String),
    Website(Website),
}

const MAX_NAME_LENGTH: usize = 60;

pub(super) fn parse(request: &str) -> Option<Opening> {
    let (first, rest) = steps(request);
    if rest.is_some_and(|rest| !stands_alone(&fold_words(rest))) {
        return None;
    }
    Some(Opening { what: openable(first)?, goes_on: rest.is_some() })
}

/// The first of two steps, as soon as it is clear what kind of step the second one is.
pub(super) fn first_step(request: &str) -> Option<Openable> {
    let (first, rest) = steps(request);
    let rest = rest?;
    // The page with the results is all that has to be opened then.
    (begins_alone(&fold_words(rest)) && !searching::opens_for_search(first, rest)).then(|| openable(first)).flatten()
}

fn steps(request: &str) -> (&str, Option<&str>) {
    let then = pattern!(r#"(?i)(?:\s*,\s*|\s+)(?:and\s+then|and|then|y\s+luego|y|luego)(?:\s+|$)"#);
    match then.find(request) {
        Some(at) => (&request[..at.start], Some(&request[at.end..])),
        None => (request, None),
    }
}

fn openable(text: &str) -> Option<Openable> {
    let open = pattern!(r#"(?i)^(?:open(?:\s+up)?|launch|abre|abrir|[aá]breme|abrirme|abras|abra|lanza|lanzar)\s+(.+)$"#);
    let switch = pattern!(r#"(?i)^(?:switch(?:\s+over)?\s+to|cambia(?:r|te)?\s+a|pasar?\s+a)\s+(.+)$"#);
    // What this names is mostly a place in the application in front, unless it is a website.
    let go = pattern!(r#"(?i)^(?:go\s+to|navigate\s+to|visit|ve\s+a|vete\s+a|ir\s+a|entrar?\s+(?:en|a)|visitar?)\s+(.+)$"#);
    let clean = |name| without_quotes(trim_outer(name)).trim();
    if let Some(name) = go.capture(text) {
        return websites::called(clean(name)).map(Openable::Website);
    }
    let (name, is_app) = match open.capture(text) {
        Some(name) => (clean(name), false),
        None => (clean(switch.capture(text)?), true),
    };
    // Without a path it can still be an application: one is called draw.io.
    if !is_app && name.contains('/') {
        return websites::called(name).map(Openable::Website);
    }
    is_clear(name).then(|| if is_app { Openable::App(name.to_owned()) } else { Openable::Named(name.to_owned()) })
}

/// Whether `name` can only be that of an application or a website.
fn is_clear(name: &str) -> bool {
    let words = fold_words(name);
    let part = pattern!(r#"^(?:the|my|el|la|los|las|mi|mis) "#).strip(&words);
    !words.is_empty()
        && name.chars().count() <= MAX_NAME_LENGTH
        && !name.contains([',', ';', ':', '!', '?'])
        && !IN_FRONT.contains(&&*part)
        && !contains_term(&words, SECOND_THOUGHTS)
}

/// Whether the model can do `rest`, which is folded, when another application is in front than the one
/// that the user was looking at. Only what surely can counts.
fn stands_alone(rest: &str) -> bool {
    begins_alone(rest) && step().capture(rest).is_some()
}

/// The same for the beginning of `rest`, which may end after its verb.
fn begins_alone(rest: &str) -> bool {
    step().is_match(rest) && names_something_new(rest)
}

/// Whether `words`, which are folded, need neither the screen nor a second thought.
pub(super) fn names_something_new(words: &str) -> bool {
    !words.is_empty()
        && !names_part_of_window(words)
        && ![SECOND_THOUGHTS, POINTING, DEFERRING].iter().any(|terms| contains_term(words, terms))
}

/// "The title" and "the second link" are likely the ones on the screen, while "the weather" is not there.
fn names_part_of_window(rest: &str) -> bool {
    pattern!(
        r#"\b(?:the (?:(?:first|second|third|last|next|previous|current|whole|full|exact) )?(?:title|heading|text|sentence|paragraph|line|quote|name|number|address|link|url|error|message|e ?mail|document|file|article|author|image|picture|photo|video|window|tab|table)s?|(?:el|la|los|las) (?:(?:primer|segund|tercer|ultim|proxim|siguiente|anterior|actual)(?:[oa]?s?|es) )?(?:titulo|encabezado|texto|frase|parrafo|linea|cita|nombre|numero|direccion|enlace|url|error|mensaje|correo|documento|archivo|fichero|articulo|autor|imagen|foto|video|ventana|pestana|tabla)(?:e?s)?)\b"#
    )
    .is_match(rest)
}

/// A step that needs nothing of the screen. It captures what comes after the verb.
fn step() -> &'static Pattern {
    pattern!(
        r#"^(?:search for|search|look up|look for|google|go to|open|play|busca|buscar|ve a|ir a|abre|abrir|pon|poner|reproduce|reproducir)(?: (\S.*))?$"#
    )
}

/// Names of applications that most other applications have a part of the same name for.
const IN_FRONT: &[&str] = &[
    "settings",
    "preferences",
    "options",
    "help",
    "history",
    "downloads",
    "bookmarks",
    "extensions",
    "add ons",
    "search",
    "terminal",
    "console",
    "code",
    "tasks",
    "library",
    "trash",
    "ajustes",
    "configuracion",
    "preferencias",
    "opciones",
    "ayuda",
    "historial",
    "descargas",
    "marcadores",
    "extensiones",
    "complementos",
    "buscar",
    "consola",
    "codigo",
    "tareas",
    "biblioteca",
    "papelera",
];

/// The user is changing their mind.
const SECOND_THOUGHTS: &[&str] = &[
    "no",
    "not",
    "don",
    "dont",
    "wait",
    "stop",
    "cancel",
    "actually",
    "sorry",
    "instead",
    "rather",
    "never",
    "nevermind",
    "mean",
    "scratch",
    "espera",
    "perdon",
    "mejor",
    "cancela",
    "digo",
    "olvida",
    "olvidalo",
    "para nada",
];

/// Words that can point at what is on the screen now.
const POINTING: &[&str] = &[
    "this",
    "that",
    "these",
    "those",
    "it",
    "its",
    "he",
    "him",
    "his",
    "she",
    "her",
    "they",
    "them",
    "their",
    "my",
    "here",
    "there",
    "what",
    "same",
    "similar",
    "other",
    "another",
    "more",
    "one",
    "ones",
    "screen",
    "page",
    "selection",
    "selected",
    "highlighted",
    "clipboard",
    "copied",
    "copy",
    "paste",
    "lo",
    "le",
    "les",
    "esto",
    "eso",
    "este",
    "ese",
    "esta",
    "esa",
    "estos",
    "esos",
    "estas",
    "esas",
    "aquel",
    "aquello",
    "su",
    "sus",
    "mi",
    "mis",
    "aqui",
    "ahi",
    "alli",
    "mismo",
    "misma",
    "parecido",
    "parecidos",
    "otro",
    "otra",
    "mas",
    "pantalla",
    "pagina",
    "seleccion",
    "seleccionado",
    "copiado",
    "copia",
    "pega",
    "portapapeles",
];

/// The user wants something later, or only in some case.
const DEFERRING: &[&str] = &[
    "if", "when", "later", "after", "before", "until", "once", "unless", "tomorrow", "seconds", "minutes", "hour", "hours", "si",
    "cuando", "despues", "antes", "hasta", "manana", "segundos", "minutos", "hora", "horas",
];
