//! Understands spoken or typed answers to a confirmation, in English and Spanish, without a model.
//!
//! Two rules keep it safe. A negation, a hesitation or a redirect ("not yet", "wait", "instead")
//! always blocks approval. Any word that belongs to neither an approval nor the pending action
//! ("yes open Spotify") makes the answer a new instruction instead of an approval.

use crate::models::{ConfirmationSubject, PendingConfirmation};
use crate::text::{contains_phrase, fold, fold_reply, reply_words};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmationReply {
    Approve,
    Deny,
    /// Ask again; neither run nor discard the action.
    Ambiguous,
    NewInstruction,
}

/// Phrases that hold "no" and still agree.
const BENIGN_NO: &[&str] =
    &["no hay problema", "no pasa nada", "no te preocupes", "no problem", "not a problem", "no worries", "no issue", "no sweat"];
const AMBIGUOUS_PHRASES: &[&str] = &[
    // English
    "not sure",
    "i am not sure",
    "im not sure",
    "i'm not sure",
    "i don't know",
    "i dont know",
    "don't know",
    "dont know",
    "idk",
    "maybe",
    "perhaps",
    "i guess",
    "guess so",
    "might be",
    "depends",
    "not really sure",
    "hard to say",
    "let me think",
    "what do you think",
    // Spanish
    "no se",
    "ni idea",
    "no estoy seguro",
    "no estoy segura",
    "quizas",
    "quiza",
    "tal vez",
    "talvez",
    "puede ser",
    "a lo mejor",
    "depende",
    "a ver",
    "supongo",
    "mas o menos",
    "de pronto",
    "quien sabe",
];
const AMBIGUOUS_WORDS: &[&str] = &[
    "maybe", "perhaps", "depends", "idk", "hmm", "hm", "uh", "um", "umm", "eh", "ehh", "mmm", "huh", "what", "quizas", "quiza",
    "depende", "supongo", "que", "como", "em",
];
const DENY_PHRASES: &[&str] = &[
    // English
    "hold on",
    "hold up",
    "hang on",
    "wait a second",
    "wait a sec",
    "wait a moment",
    "never mind",
    "nevermind",
    "do not",
    "dont",
    "don't",
    "not yet",
    "not now",
    "better not",
    "rather not",
    "actually no",
    "no thanks",
    "no thank you",
    "stop it",
    "forget it",
    "forget that",
    "scratch that",
    "leave it",
    "skip it",
    "cancel that",
    "cancel it",
    "abort it",
    "back off",
    "call it off",
    "dont do it",
    "don't do it",
    "dont send",
    "don't send",
    "dont delete",
    "don't delete",
    // Spanish
    "mejor no",
    "ni se te ocurra",
    "no gracias",
    "no confirmo",
    "no permitir",
    "no permitas",
    "no lo hagas",
    "no hagas eso",
    "no envies",
    "no mandes",
    "no borres",
    "no elimines",
    "no compres",
    "no pagues",
    "no quiero",
    "todavia no",
    "aun no",
    "ahora no",
    "un segundo",
    "un momento",
    "dejalo asi",
    "dejemolo asi",
    "salta eso",
    "olvidalo",
];
const DENY_WORDS: &[&str] = &[
    // English
    "no",
    "not",
    "nope",
    "nah",
    "nada",
    "never",
    "negative",
    "dont",
    "don't",
    "cancel",
    "canceled",
    "cancelled",
    "abort",
    "deny",
    "decline",
    "reject",
    "refuse",
    "stop",
    "wait",
    "pause",
    "hold",
    "hang",
    "scratch",
    "forget",
    "skip",
    // Spanish
    "nunca",
    "jamas",
    "negativo",
    "cancelar",
    "cancela",
    "cancelado",
    "cancelalo",
    "abortar",
    "aborta",
    "denegar",
    "deniega",
    "rechazar",
    "rechaza",
    "para",
    "parar",
    "detente",
    "detener",
    "frena",
    "espera",
    "esperate",
    "aguanta",
    "quieta",
    "quieto",
    "olvida",
    "olvidalo",
    "deja",
    "dejalo",
    "todavia",
    "aun",
];
/// Words that ask for something different.
const REDIRECT_WORDS: &[&str] =
    &["instead", "rather", "actually", "vez", "cambio", "diferente", "different", "other", "otra", "otro"];
const APPROVE_PHRASES: &[&str] = &[
    // English
    "go ahead",
    "go for it",
    "go on",
    "keep going",
    "carry on",
    "move forward",
    "do it",
    "just do it",
    "do that",
    "make it happen",
    "let's do it",
    "lets do it",
    "let's go",
    "lets go",
    "allow it",
    "grant it",
    "accept it",
    "confirm it",
    "approve it",
    "pull the trigger",
    "all right",
    "all good",
    "sounds good",
    "looks good",
    "good to go",
    "you're good",
    "youre good",
    "you are good",
    "that's fine",
    "thats fine",
    "it's fine",
    "its fine",
    "fine by me",
    "works for me",
    "sure thing",
    "for sure",
    "of course",
    "yes please",
    "please do",
    "uh huh",
    "mmm hmm",
    "mhm",
    "copy that",
    "confirm action",
    "confirm the action",
    "i approve",
    "i confirm",
    "i allow",
    "i accept",
    "i agree",
    // Spanish + LatAm colloquial
    "de una",
    "con toda",
    "sin miedo",
    "por supuesto",
    "esta bien",
    "de acuerdo",
    "todo bien",
    "confirmo la accion",
    "confirmar la accion",
    "si confirmo",
    "dale hazlo",
    "si dale",
    "dale ya",
    "hazlo ya",
    "hazlo pues",
    "si hazlo",
    "claro que si",
    "obvio que si",
    "hacele pues",
    "hagale pues",
    "hagale de una",
    "dale de una",
    "metele",
    "si porfa",
    "si por favor",
    "vamos con eso",
];
/// What approves an action besides [`APPROVE_WORDS`], and what it can be about. Where no action is pending,
/// "send the email" asks for something else.
const ACTION_WORDS: &[&str] = &[
    "fire", "send", "ship", "delete", "remove", "trash", "click", "press", "tap", "push", "hit", "run", "execute", "submit",
    "post", "buy", "pay", "save", "close",
];
const ACTION_FILLERS: &[&str] =
    &["action", "button", "message", "email", "mail", "file", "item", "accion", "boton", "mensaje", "correo", "archivo"];
/// The same for a request for more steps.
const STEP_WORDS: &[&str] = &["more", "mas"];
/// With the usual number of steps as speech recognition may spell it. In digits any number that was asked for counts.
const STEP_FILLERS: &[&str] = &["step", "steps", "task", "fourteen", "paso", "pasos", "tarea", "catorce"];
const APPROVE_WORDS: &[&str] = &[
    // English
    "yes",
    "yeah",
    "yep",
    "yup",
    "yea",
    "ya",
    "sure",
    "certainly",
    "definitely",
    "absolutely",
    "totally",
    "indeed",
    "positively",
    "affirmative",
    "roger",
    "confirm",
    "confirmed",
    "approve",
    "approved",
    "allow",
    "allowed",
    "grant",
    "accept",
    "accepted",
    "agree",
    "proceed",
    "continue",
    "go",
    "ahead",
    "forward",
    "alright",
    "aight",
    "fine",
    "good",
    "great",
    "perfect",
    "cool",
    "bet",
    "copy",
    "ok",
    "okay",
    "okey",
    "oki",
    "k",
    "mhm",
    // Spanish + LatAm colloquial
    "si",
    "dale",
    "hazlo",
    "hacelo",
    "hacele",
    "hagale",
    "va",
    "vamos",
    "venga",
    "claro",
    "obvio",
    "seguro",
    "listo",
    "hecho",
    "adelante",
    "sigue",
    "continua",
    "procede",
    "proceder",
    "confirmo",
    "confirmar",
    "confirma",
    "confirmado",
    "acepto",
    "aceptar",
    "acepta",
    "autorizo",
    "autorizar",
    "autoriza",
    "permitir",
    "permito",
    "permite",
    "apruebo",
    "aprobar",
    "aprueba",
    "efectivamente",
    "correcto",
    "exacto",
    "perfecto",
    "genial",
    "bien",
    "bueno",
    "vale",
    "aja",
    "sip",
    "simon",
    "jalo",
    "ejecuta",
    "ejecutalo",
    "envia",
    "envialo",
    "enviala",
    "manda",
    "mandalo",
    "publica",
    "publicalo",
    "borra",
    "borralo",
    "elimina",
    "eliminalo",
    "hunde",
    "hundelo",
    "presiona",
    "presionalo",
    "pica",
    "picalo",
    "aprieta",
    "aprietalo",
    "clica",
    "clicalo",
    "toca",
    "tocalo",
    "paga",
    "pagalo",
    "compra",
    "compralo",
    "guarda",
    "guardalo",
    "cierra",
    "cierralo",
    "sube",
    "subelo",
    "metele",
];
/// Words that neither approve nor ask for anything, first in English and then in Spanish.
const FILLERS: &[&str] = &[
    "i", "i'm", "im", "you", "you're", "youre", "we", "let's", "lets", "it", "it's", "its", "that", "that's", "thats", "this",
    "the", "a", "an", "my", "your", "me", "in", "on", "to", "for", "of", "by", "with", "and", "or", "is", "are", "be", "do",
    "make", "happen", "thing", "sounds", "looks", "works", "away", "full", "all", "course", "now", "already", "just", "right",
    "please", "pls", "man", "dude", "bro", "hey", "um", "el", "la", "los", "las", "lo", "un", "una", "eso", "esa", "esto",
    "esta", "en", "al", "del", "para", "sobre", "a", "y", "e", "o", "que", "de", "con", "por", "favor", "porfa", "pues",
    "entonces", "ahi", "aqui", "ahora", "vez", "todo", "toda", "mi", "tu", "parcero", "amigo", "oye", "ey", "eh", "em",
];

const LONGEST_UNSURE_REPLY: usize = 6;
const LONGEST_APPROVAL: usize = 9;

pub fn classify(reply: &str, pending: Option<&PendingConfirmation>) -> ConfirmationReply {
    let mut text = fold_reply(reply);
    if text.is_empty() {
        return ConfirmationReply::NewInstruction;
    }
    let mut agreed = false;
    for idiom in BENIGN_NO {
        if contains_phrase(&text, idiom) {
            agreed = true;
            text = fold_reply(&text.replace(idiom, " "));
        }
    }
    let words = reply_words(&text);
    if words.is_empty() {
        return if agreed { ConfirmationReply::Approve } else { ConfirmationReply::NewInstruction };
    }

    let (own_words, own_fillers, known_text) = match pending.map(|pending| &pending.subject) {
        Some(ConfirmationSubject::MoreSteps { count, .. }) => (STEP_WORDS, STEP_FILLERS, count.to_string()),
        Some(ConfirmationSubject::Action { action, risk_reason, target_app }) => {
            (ACTION_WORDS, ACTION_FILLERS, fold(&format!("{} {risk_reason} {target_app}", action.reason)))
        }
        None => (ACTION_WORDS, ACTION_FILLERS, String::new()),
    };
    let approves = |word: &&str| APPROVE_WORDS.contains(word) || own_words.contains(word);
    let is_filler = |word: &&str| FILLERS.contains(word) || own_fillers.contains(word);

    let any_word = |list: &[&str]| words.iter().any(|w| list.contains(w));
    let any_phrase = |list: &[&str]| list.iter().any(|p| contains_phrase(&text, p));

    // "Not sure" holds a negation, so uncertainty is checked before denial.
    if words.len() <= LONGEST_UNSURE_REPLY {
        let decided = any_word(DENY_WORDS) || words.iter().any(approves) || any_phrase(APPROVE_PHRASES);
        if any_phrase(AMBIGUOUS_PHRASES) || (any_word(AMBIGUOUS_WORDS) && !decided) {
            return ConfirmationReply::Ambiguous;
        }
    }
    if any_phrase(DENY_PHRASES) || any_word(DENY_WORDS) {
        return ConfirmationReply::Deny;
    }
    if any_word(REDIRECT_WORDS) {
        return ConfirmationReply::NewInstruction;
    }

    if words.len() <= LONGEST_APPROVAL {
        let known = |word: &&str| {
            approves(word) || is_filler(word) || known_text == *word || (word.chars().count() >= 3 && known_text.contains(*word))
        };
        let phrase_approves = |phrase: &&str| {
            contains_phrase(&text, phrase) && words.iter().all(|w| known(w) || phrase.split(' ').any(|p| p == *w))
        };
        if APPROVE_PHRASES.iter().any(phrase_approves) || (words.iter().any(approves) && words.iter().all(known)) {
            return ConfirmationReply::Approve;
        }
    }

    let only_fillers = words.iter().all(|w| is_filler(w) || AMBIGUOUS_WORDS.contains(w));
    if words.len() <= 3 && only_fillers { ConfirmationReply::Ambiguous } else { ConfirmationReply::NewInstruction }
}

/// Whether to answer `text` in Spanish. `default_spanish` decides when the text does not tell.
pub fn looks_spanish(text: &str, default_spanish: bool) -> bool {
    if text.contains(['¿', '¡', 'ñ', 'Ñ', 'á', 'é', 'í', 'ó', 'ú', 'ü', 'Á', 'É', 'Í', 'Ó', 'Ú', 'Ü']) {
        return true;
    }
    const SPANISH: &[&str] = &[
        " por favor ",
        " dale ",
        " hazlo ",
        " abre ",
        " cierra ",
        " escribe ",
        " dibuja ",
        " envia ",
        " borra ",
        " elimina ",
        " busca ",
        " sube ",
        " quita ",
        " quiero ",
        " puedes ",
        " dime ",
        " donde ",
        " esta ",
        " este ",
        " esto ",
        " para ",
        " con ",
        " que ",
        " como ",
        " una ",
        " unos ",
        " pero ",
        " mejor ",
        " tambien ",
        " quizas ",
        " tal vez ",
        " no se ",
        " si ",
    ];
    const ENGLISH: &[&str] = &[
        " please ",
        " open ",
        " close ",
        " click ",
        " type ",
        " draw ",
        " send ",
        " delete ",
        " search ",
        " upload ",
        " remove ",
        " want ",
        " can you ",
        " tell me ",
        " where ",
        " the ",
        " this ",
        " that ",
        " with ",
        " what ",
        " how ",
        " yes ",
        " maybe ",
    ];
    let padded = format!(" {} ", text.trim().to_lowercase());
    let hits = |markers: &[&str]| markers.iter().filter(|m| padded.contains(**m)).count();
    match hits(SPANISH).cmp(&hits(ENGLISH)) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Less => false,
        std::cmp::Ordering::Equal => default_spanish,
    }
}

/// The question spoken and shown with a pending confirmation.
pub fn prompt_hint(spanish: bool, needs_clarification: bool) -> &'static str {
    match (spanish, needs_clarification) {
        (true, false) => "¿Continuar? Sí o no",
        (true, true) => "No quedó claro. ¿Continuar? Sí o no",
        (false, false) => "Continue? Yes or no",
        (false, true) => "Not clear. Continue? Yes or no",
    }
}
