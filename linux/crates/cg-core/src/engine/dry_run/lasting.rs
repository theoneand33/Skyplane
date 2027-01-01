//! Tells what cannot be taken back or reaches other people: sending, posting, publishing, deleting, discarding, paying
//! and signing out. It is wider than the list in [`safety`](crate::safety), which decides when the user is asked: a word too
//! many only means that the model does it.

use crate::engine::join;
use crate::models::ScreenFrame;
use crate::text::{contains_term, fold_words};

/// As [`fold_words`] writes them.
const WORDS: &[&str] = &[
    // Sending and posting
    "send",
    "resend",
    "submit",
    "post",
    "repost",
    "publish",
    "tweet",
    "retweet",
    "share",
    "broadcast",
    "reply",
    "reply all",
    "comment",
    "invite",
    "confirm",
    "envia",
    "enviar",
    "envie",
    "reenviar",
    "manda",
    "mandar",
    "publica",
    "publicar",
    "publique",
    "postear",
    "tuitear",
    "twittear",
    "comparte",
    "compartir",
    "difundir",
    "responde",
    "responder",
    "comenta",
    "comentar",
    "invita",
    "invitar",
    "confirma",
    "confirmar",
    // Deleting and discarding
    "delete",
    "deletes",
    "remove",
    "erase",
    "trash",
    "bin",
    "wastebasket",
    "discard",
    "destroy",
    "wipe",
    "purge",
    "uninstall",
    "format disk",
    "format drive",
    "reset",
    "revert",
    "overwrite",
    "replace",
    "empty",
    "clear all",
    "clear history",
    "clear data",
    "clear chat",
    "don t save",
    "dont save",
    "do not save",
    "without saving",
    "elimina",
    "eliminar",
    "elimine",
    "borra",
    "borrar",
    "borre",
    "suprime",
    "suprimir",
    "quita",
    "quitar",
    "papelera",
    "basura",
    "descarta",
    "descartar",
    "desecha",
    "desechar",
    "destruir",
    "desinstala",
    "desinstalar",
    "formatear",
    "restablecer",
    "revertir",
    "sobrescribir",
    "reemplazar",
    "vacia",
    "vaciar",
    "no guardar",
    "sin guardar",
    // Paying
    "pay",
    "buy",
    "purchase",
    "checkout",
    "check out",
    "place order",
    "place your order",
    "order now",
    "subscribe",
    "donate",
    "transfer",
    "paga",
    "pagar",
    "pague",
    "compra",
    "comprar",
    "realizar pedido",
    "hacer pedido",
    "tramitar pedido",
    "finalizar pedido",
    "suscribir",
    "donar",
    "transferir",
    // Signing out
    "sign out",
    "signout",
    "sign off",
    "log out",
    "logout",
    "log off",
    "logoff",
    "cerrar sesion",
    "cerrar la sesion",
    "cierra sesion",
    "cierra la sesion",
    "finalizar sesion",
    "desconectar",
    "salir",
];

/// Labels that say yes to a question, whatever that is.
const ANSWERS: &[&str] = &["ok", "okay", "yes", "accept", "continue", "proceed", "si", "aceptar", "acepto", "continuar"];

/// What tells that a text goes to somebody, so that Enter sends it.
const MESSAGES: &[&str] =
    &["message", "messages", "chat", "tell", "write to", "mensaje", "mensajes", "dile", "diles", "escribe a", "comentario"];

pub(super) fn has_word(text: &str) -> bool {
    let words = fold_words(text);
    // "Envíalo" and "eliminarlos" are "envía" and "eliminar" with a pronoun.
    let bare = words.split(' ').map(without_pronouns).collect::<Vec<_>>().join(" ");
    contains_term(&words, WORDS) || contains_term(&bare, WORDS)
}

fn without_pronouns(mut word: &str) -> &str {
    const PRONOUNS: &[&str] = &["los", "las", "les", "lo", "la", "le", "me", "te", "se", "nos"];
    while let Some(bare) = PRONOUNS.iter().find_map(|pronoun| word.strip_suffix(pronoun)).filter(|bare| bare.len() >= 4) {
        word = bare;
    }
    word
}

/// Whether a click on `label` does, in a step that the user taught with `instruction`.
pub(super) fn is_click(label: &str, instruction: &str, on: &ScreenFrame) -> bool {
    let asks = || on.controls.iter().flat_map(|all| &all.named).any(|control| has_word(&control.label));
    has_word(label) || ANSWERS.contains(&fold_words(label).as_str()) && (has_word(instruction) || asks())
}

/// Whether Enter does, going by the instruction and by what the field with the keyboard is called.
pub(super) fn is_enter(instruction: &str, on: &ScreenFrame) -> bool {
    let place = join::focused(on).and_then(|field| field.place);
    let controls = on.controls.iter().flat_map(|all| &all.named);
    let mut field = controls.filter(|control| place.is_some() && control.place == place).map(|control| control.label.as_str());
    let is_for_somebody = |text: &str| has_word(text) || contains_term(&fold_words(text), MESSAGES);
    is_for_somebody(instruction) || field.any(is_for_somebody)
}
