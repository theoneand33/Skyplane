//! Recognises, from accessibility data, controls and dialogs that automation must not touch.
//! Role names are the ones AT-SPI reports, for example `password text`.

use crate::text::{contains_term, fold_words};

/// A field that holds a password, a code or a card number.
pub fn is_credential(role: &str, labels: &[&str], value: &str) -> bool {
    let value = value.trim();
    let masked = value.chars().count() >= 2 && value.chars().all(|c| "•●*·".contains(c));
    role == "password text" || masked || contains_term(&fold_words(&labels.join(" ")), CREDENTIAL_TERMS)
}

/// A terminal pane inside another application, such as an editor.
pub fn is_embedded_terminal(role: &str, labels: &[&str]) -> bool {
    role == "terminal" || contains_term(&fold_words(&labels.join(" ")), TERMINAL_TERMS)
}

const CREDENTIAL_TERMS: &[&str] = &[
    "password",
    "passwd",
    "contrasena",
    "clave",
    "passcode",
    "passphrase",
    "pin",
    "otp",
    "2fa",
    "mfa",
    "codigo de verificacion",
    "verification code",
    "security code",
    "codigo de seguridad",
    "api key",
    "apikey",
    "access token",
    "secret",
    "secreto",
    "credencial",
    "credential",
    "cvv",
    "cvc",
    "credit card",
    "tarjeta de credito",
    "numero de tarjeta",
    "card number",
    "iban",
    "private key",
    "clave privada",
    "seed phrase",
    "recovery key",
];
const TERMINAL_TERMS: &[&str] = &[
    "terminal",
    "xterm",
    "consola",
    "console",
    "shell",
    "zsh",
    "bash",
    "fish",
    "pty",
    "tty",
    "vterm",
    "powershell",
    "command prompt",
    "linea de comandos",
    "command line",
];
