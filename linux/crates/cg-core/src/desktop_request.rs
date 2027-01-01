//! Recognises instructions that are one keyboard shortcut, by its purpose or its keys, a search on the page, one scroll, one
//! click on something named, one search on a website, one thing to open, or one change of what plays, the volume or
//! the window in front, in English and Spanish, so they run at once and without a model. Anything negated or unclear
//! gives `None` and goes to the model. Several of them in one sentence are found by [`steps`]. In any other sentence
//! with several steps something can be opened before the model does the rest.
//!
//! The beginning of a sentence can be a request of its own: "open Notes" is one, and "open Notes and paste
//! this" is none.

mod controls;
mod keys;
mod opening;
mod scrolling;
mod searching;
mod steps;
mod websites;

pub use opening::{Openable, Opening};
pub use scrolling::{Amount, Scrolling, Way};
pub use steps::{is_whole, steps};
pub(crate) use websites::unlisted_in as addresses;
pub use websites::{Website, called as website};

use crate::desktop_control::DesktopControl;
use crate::key_chord::KeyChord;
use crate::phrases::courtesy::{trim_outer, without_politeness};
use crate::speech_cleanup::awaits_correction;
use crate::text::{fold_words, pattern, patterns};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shortcut {
    Copy,
    SelectAll,
    NextTab,
    PreviousTab,
    NewTab,
    CloseTab,
    Reload,
    AddressBar,
    GoBack,
    GoForward,
    Save,
    ZoomIn,
    ZoomOut,
    Tab,
    ShiftTab,
    Escape,
    Undo,
    Redo,
    Find,
}

#[derive(Debug, Clone, PartialEq)]
pub enum DesktopRequest {
    Shortcut(Shortcut),
    /// Keys that the user named.
    Press(KeyChord),
    FindInPage {
        query: String,
    },
    Scroll(Scrolling),
    /// Take back the last thing that Skyplane did, whatever that was.
    UndoStep,
    /// What the user called the thing to click, as they wrote it.
    Click {
        label: String,
    },
    Open(Opening),
    /// The page with the results of a search on a website.
    SearchWebsite(Website),
    /// Only [`steps`] finds this one: whether a text can be typed depends on what has the keyboard.
    Type {
        text: String,
    },
    Control(DesktopControl),
}

const MAX_LENGTH: usize = 260;
const MAX_QUERY_LENGTH: usize = 120;
/// What says nothing about what to look for.
const PRONOUNS: &[&str] = &["eso", "esto", "algo", "that", "this", "it", "something"];

pub fn parse(input: &str) -> Option<DesktopRequest> {
    let text = plain(input)?;
    let compound = pattern!(
        r#"(?i)(?:(?:\s+y\s+|,\s*)(?:luego|despu[eé]s|despues|entonces|ahora)\b|(?:\s+and\s+|,\s*)(?:then|after|afterwards)\b|(?:\s+y\s+|,\s*)(?:haz\s+clic|haz\s+click|hacer\s+clic|clica|clickea|clic|click|pulsa|pulsar|presiona|presionar|toca|escribe|escribir|dicta|teclea|se[ñn]ala|apunta|sube|baja|despl[aá]zate|desplazate|haz\s+scroll|copia|copiar|pega|pegar|corta|selecciona|seleccionar|abre|abrir|cierra|cerrar|env[ií]a|envia|enviar|manda|mandar|borra|borrar|elimina|eliminar|confirma|confirmar|paga|pagar|compra|comprar|busca|buscar|guarda|guardar|dale|cambia|pasa|ve\s+a|deshaz|rehaz)\b|(?:\s+and\s+|,\s*)(?:click|press|tap|hit|type|write|dictate|point|hover|scroll|copy|paste|cut|select|open|close|send|submit|delete|remove|erase|confirm|pay|buy|search|find|save|switch|go\s+to|undo|redo)\b|\b(?:antes\s+de|despu[eé]s\s+de|despues\s+de|para\s+luego)\s+|\b(?:before|after)\s+(?:clicking|pressing|typing|sending|deleting|opening|closing|scrolling|that)\b)"#
    );
    let request = without_request(&text);
    if !is_unfinished(input)
        && let Some(results) = searching::parse(&request)
    {
        return Some(DesktopRequest::SearchWebsite(results));
    }
    let is_compound = compound.is_match(&text) || [";", "&&", "||"].iter().any(|s| text.contains(s));
    // "Open Mail," or "Open Visual Studio..." is not finished.
    let is_whole = !breaks_off(input);
    let opening = || if is_whole { opening::parse(&request).map(DesktopRequest::Open) } else { None };
    // "Close the window..." can go on with which one.
    let control = || if is_whole { controls::parse(&fold_words(&request)).map(DesktopRequest::Control) } else { None };
    if is_compound {
        return opening();
    }
    find_query(&request)
        .map(|query| DesktopRequest::FindInPage { query })
        .or_else(|| UNDO_STEP.contains(&fold_words(&request).as_str()).then_some(DesktopRequest::UndoStep))
        .or_else(|| shortcut(&fold_words(&request)).map(DesktopRequest::Shortcut))
        .or_else(|| keys::parse(&request).map(DesktopRequest::Press))
        .or_else(|| scrolling::parse(&fold_words(&request)).map(DesktopRequest::Scroll))
        .or_else(|| click_label(&request).map(|label| DesktopRequest::Click { label }))
        .or_else(control)
        .or_else(opening)
}

/// What the user wants to click, if all of `input` is its name, such as "Cut and paste".
pub fn click(input: &str) -> Option<String> {
    click_label(&without_request(&plain(input)?))
}

/// What the user wants to have open, whatever comes after it. This is for the beginning of a sentence, such
/// as "open Firefox and search for". `None` until the second step has begun, because "open Notes" can become
/// "open Notes and paste this", which needs the window in front.
pub fn opens_first(so_far: &str) -> Option<Openable> {
    opening::first_step(&without_request(&plain(so_far)?))
}

/// The addresses that Skyplane itself opens for `instruction`, or for its first step.
pub(crate) fn websites_in(instruction: &str) -> Vec<String> {
    let site = |what: Openable| match what {
        Openable::Named(said) => website(&said),
        Openable::Website(site) => Some(site),
        Openable::App(_) => None,
    };
    let sites = steps(instruction).into_iter().flatten().filter_map(|request| match request {
        DesktopRequest::Open(opening) => site(opening.what),
        DesktopRequest::SearchWebsite(results) => Some(results),
        _ => None,
    });
    sites.chain(opens_first(instruction).and_then(site)).map(|site| site.url).collect()
}

/// Whether the user can hardly have finished, going by the last word or what the speech recognition put
/// after it.
pub fn is_unfinished(text: &str) -> bool {
    const LINKS: &[&str] = &[
        "and", "or", "then", "to", "for", "of", "with", "from", "the", "a", "an", "my", "y", "o", "de", "del", "con", "el", "un",
        "una", "mi",
    ];
    breaks_off(text) || awaits_correction(text) || fold_words(text).rsplit(' ').next().is_some_and(|last| LINKS.contains(&last))
}

fn breaks_off(text: &str) -> bool {
    let text = text.trim_end();
    text.ends_with([',', '…', '-', ':']) || text.ends_with("..")
}

/// Whether a sentence ends in the middle of `text`. What comes then can be another instruction.
fn has_several_sentences(text: &str) -> bool {
    pattern!(r"[.?!…]\s+\S").is_match(text)
}

/// The text without what is only polite. `None` if it asks for nothing that is to be done now.
fn plain(input: &str) -> Option<String> {
    if input.contains(char::is_control) {
        return None;
    }
    let text = without_politeness(input);
    let negated_or_deferred = pattern!(
        r#"(?i)^(?:no|don'?t|do\s+not|never|nunca|jam[aá]s|if|when|later|after|before|si|cuando|luego|despu[eé]s|m[aá]s\s+tarde|antes)\s+"#
    );
    (!text.is_empty() && text.chars().count() <= MAX_LENGTH && !negated_or_deferred.is_match(&text)).then_some(text)
}

/// "Open Firefox" for "could you open Firefox".
fn without_request(text: &str) -> String {
    let request = pattern!(
        r#"(?i)^(?:(?:me\s+)?(?:puedes|podr[ií]as|pod[eé]s)\s+|(?:quiero|quisiera|necesito|me\s+gustar[ií]a)\s+(?:que\s+(?:me\s+)?)?|(?:hazme\s+el\s+favor\s+de|te\s+importa)\s+|(?:can|could|would)\s+you\s+(?:please\s+)?|i\s+(?:want|would\s+like|need)\s+(?:you\s+)?to\s+)"#
    )
    .strip(text);
    request.trim().to_owned()
}

/// The text to look for, exactly as the user wrote it.
fn find_query(text: &str) -> Option<String> {
    let forms = patterns![
        r#"(?i)^(?:busca|buscar|encuentra|encontrar|localiza|localizar)\s+(?:(?:la\s+palabra|el\s+texto|la\s+frase|el\s+t[eé]rmino)\s+)?(.+?)\s+(?:en\s+(?:esta\s+p[aá]gina|la\s+p[aá]gina|este\s+documento|el\s+documento|este\s+archivo|el\s+archivo|esta\s+pantalla|la\s+pantalla)|aqu[ií])$"#,
        r#"(?i)^(?:busca|buscar|encuentra|encontrar)\s+en\s+(?:esta\s+p[aá]gina|la\s+p[aá]gina|este\s+documento|el\s+documento)\s+(?:(?:la\s+palabra|el\s+texto|la\s+frase|el\s+t[eé]rmino)\s+)?(.+)$"#,
        r#"(?i)^(?:find|search(?:\s+for)?|look\s+for)\s+(?:(?:the\s+word|the\s+text|the\s+phrase|the\s+term)\s+)?(.+?)\s+(?:on|in)\s+(?:this\s+page|the\s+page|this\s+document|the\s+document|this\s+file|the\s+file|page)$"#,
        r#"(?i)^(?:find|search)\s+(?:(?:on|in)\s+)?(?:this\s+page|the\s+page)\s+(?:for\s+)?(?:(?:the\s+word|the\s+text|the\s+phrase)\s+)?(.+)$"#
    ];
    let query = forms
        .iter()
        .filter_map(|form| form.capture(text))
        .map(|query| without_quotes(trim_outer(query)).trim())
        .find(|query| !query.is_empty() && query.chars().count() <= MAX_QUERY_LENGTH)?;
    (!PRONOUNS.contains(&fold_words(query).as_str())).then(|| query.to_owned())
}

/// The name in "click Save" or "haz clic en el botón Guardar".
fn click_label(text: &str) -> Option<String> {
    let forms = patterns![
        r#"(?i)^(?:click|tap)\s+(?:on\s+)?(.+)$"#,
        r#"(?i)^(?:(?:haz|hacer|da|dar)\s+cli[ck]k?|clica|clicar|clickea|cliquea)\s+(?:en|sobre|a)\s+(.+)$"#
    ];
    let label = without_quotes(trim_outer(forms.iter().find_map(|form| form.capture(text))?)).trim();
    // Words that point at something instead of naming it.
    const POINTING: &[&str] = &["it", "that", "this", "here", "there", "eso", "esto", "ese", "este", "aqui", "ahi", "alli"];
    let folded = fold_words(label);
    let names_it = !folded.is_empty() && !POINTING.contains(&folded.as_str()) && label.chars().count() <= MAX_QUERY_LENGTH;
    names_it.then(|| label.to_owned())
}

fn without_quotes(text: &str) -> &str {
    [('"', '"'), ('\'', '\''), ('«', '»'), ('“', '”')]
        .iter()
        .find_map(|(open, close)| text.strip_prefix(*open)?.strip_suffix(*close))
        .unwrap_or(text)
}

fn shortcut(folded: &str) -> Option<Shortcut> {
    PHRASES.iter().find(|(_, phrases)| phrases.contains(&folded)).map(|(shortcut, _)| *shortcut)
}

/// These mean what Skyplane did. "Undo" alone is the shortcut of the application.
const UNDO_STEP: &[&str] = &[
    "deshaz eso",
    "deshaz esto",
    "deshazlo",
    "deshacer eso",
    "deshaz lo que hiciste",
    "deshaz lo que has hecho",
    "deshaz lo ultimo que hiciste",
    "deshaz el ultimo paso",
    "deshaz tu ultimo paso",
    "deshaz la ultima accion",
    "revierte eso",
    "undo that",
    "undo this",
    "undo it",
    "undo what you did",
    "undo what you just did",
    "undo the last step",
    "undo last step",
    "undo your last step",
    "undo the last action",
    "undo last action",
    "undo your last action",
    "take that back",
    "reverse that",
    "revert that",
];

const PHRASES: &[(Shortcut, &[&str])] = &[
    (
        Shortcut::Copy,
        &[
            "copia",
            "copiar",
            "copialo",
            "copiala",
            "copia eso",
            "copia esto",
            "copia la seleccion",
            "copia el texto",
            "copiar seleccion",
            "copiar texto",
            "copy",
            "copy it",
            "copy that",
            "copy this",
            "copy selection",
            "copy the selection",
            "copy text",
            "copy the text",
        ],
    ),
    (
        Shortcut::SelectAll,
        &["selecciona todo", "seleccionar todo", "marca todo", "marcar todo", "elige todo", "select all", "select everything"],
    ),
    (
        Shortcut::NextTab,
        &[
            "pestana siguiente",
            "siguiente pestana",
            "pasa a la siguiente pestana",
            "pasa a la pestana siguiente",
            "ve a la siguiente pestana",
            "ve a la pestana siguiente",
            "cambia a la siguiente pestana",
            "cambia a la pestana siguiente",
            "ir a la siguiente pestana",
            "next tab",
            "switch to next tab",
            "switch to the next tab",
            "go to next tab",
            "go to the next tab",
        ],
    ),
    (
        Shortcut::PreviousTab,
        &[
            "pestana anterior",
            "anterior pestana",
            "pasa a la pestana anterior",
            "ve a la pestana anterior",
            "vuelve a la pestana anterior",
            "cambia a la pestana anterior",
            "ir a la pestana anterior",
            "previous tab",
            "prev tab",
            "switch to previous tab",
            "switch to the previous tab",
            "go to previous tab",
            "go to the previous tab",
            "back to previous tab",
        ],
    ),
    (
        Shortcut::Tab,
        &[
            "pulsa tabulador",
            "pulsa el tabulador",
            "presiona tabulador",
            "presiona el tabulador",
            "pulsa tab",
            "presiona tab",
            "tabulador",
            "siguiente campo",
            "press tab",
            "hit tab",
            "tab",
            "tab key",
            "next field",
        ],
    ),
    (
        Shortcut::ShiftTab,
        &[
            "pulsa shift tab",
            "presiona shift tab",
            "pulsa mayusculas tabulador",
            "tabulador atras",
            "campo anterior",
            "press shift tab",
            "hit shift tab",
            "shift tab",
            "previous field",
        ],
    ),
    (
        Shortcut::Escape,
        &[
            "pulsa escape",
            "presiona escape",
            "pulsa esc",
            "presiona esc",
            "tecla escape",
            "press escape",
            "hit escape",
            "press esc",
            "hit esc",
            "escape",
            "escape key",
        ],
    ),
    (
        Shortcut::Undo,
        &[
            "deshaz",
            "deshacer",
            "deshaz el ultimo cambio",
            "deshacer el ultimo cambio",
            "undo",
            "undo last change",
            "undo the last change",
        ],
    ),
    (Shortcut::Redo, &["rehaz", "rehacer", "rehaz eso", "redo", "redo that", "redo last change"]),
    (
        Shortcut::Find,
        &[
            "abre buscar",
            "buscar en la pagina",
            "busca en la pagina",
            "buscar en esta pagina",
            "busca en esta pagina",
            "abre el buscador",
            "open find",
            "find in page",
            "find on page",
            "find on this page",
            "search in page",
            "search on page",
            "search this page",
        ],
    ),
    (
        Shortcut::NewTab,
        &[
            "nueva pestana",
            "abre una nueva pestana",
            "abre nueva pestana",
            "abrir nueva pestana",
            "abrir una nueva pestana",
            "crea una nueva pestana",
            "new tab",
            "open a new tab",
            "open new tab",
        ],
    ),
    (
        Shortcut::CloseTab,
        &[
            "cierra esta pestana",
            "cierra la pestana",
            "cerrar esta pestana",
            "cerrar la pestana",
            "cierra pestana",
            "cerrar pestana",
            "close tab",
            "close this tab",
            "close the tab",
        ],
    ),
    (
        Shortcut::Reload,
        &[
            "recarga",
            "recargar",
            "recarga la pagina",
            "recargar la pagina",
            "recarga esta pagina",
            "actualiza la pagina",
            "actualizar la pagina",
            "refresca la pagina",
            "refrescar la pagina",
            "reload",
            "reload page",
            "reload this page",
            "reload the page",
            "refresh",
            "refresh page",
            "refresh this page",
            "refresh the page",
        ],
    ),
    (
        Shortcut::AddressBar,
        &[
            "barra de direcciones",
            "enfoca la barra de direcciones",
            "ve a la barra de direcciones",
            "selecciona la url",
            "selecciona la direccion",
            "address bar",
            "focus address bar",
            "focus the address bar",
            "select address bar",
            "select url",
        ],
    ),
    (
        Shortcut::GoBack,
        &[
            "pagina anterior",
            "ve atras",
            "ir atras",
            "vuelve atras",
            "volver atras",
            "retrocede",
            "go back",
            "previous page",
            "navigate back",
        ],
    ),
    (
        Shortcut::GoForward,
        &["pagina siguiente", "ve adelante", "ir adelante", "avanza", "go forward", "next page", "navigate forward"],
    ),
    (
        Shortcut::Save,
        &[
            "guarda",
            "guardar",
            "guarda esto",
            "guarda el archivo",
            "guardar archivo",
            "guarda los cambios",
            "save",
            "save file",
            "save this",
            "save changes",
            "save document",
        ],
    ),
    (
        Shortcut::ZoomIn,
        &[
            "acerca",
            "acerca un poco",
            "acercar",
            "haz zoom",
            "hacer zoom",
            "aumenta el zoom",
            "sube el zoom",
            "zoom in",
            "zoom in a bit",
            "zoom in a little",
            "zoom in more",
            "increase zoom",
        ],
    ),
    (
        Shortcut::ZoomOut,
        &[
            "aleja",
            "aleja un poco",
            "alejar",
            "quita zoom",
            "baja el zoom",
            "reduce el zoom",
            "zoom out",
            "zoom out a bit",
            "zoom out a little",
            "zoom out more",
            "decrease zoom",
        ],
    ),
];
