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

/// A dialog in which the system asks for permission or authentication.
pub fn is_permission_dialog(window_role: &str, texts: &[&str]) -> bool {
    let text = fold_words(&texts.join(" "));
    PERMISSION_PHRASES.iter().any(|phrase| text.contains(phrase))
        || (matches!(window_role, "dialog" | "alert") && contains_term(&text, PERMISSION_TERMS))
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
const PERMISSION_PHRASES: &[&str] = &[
    "would like to",
    "quisiera",
    "quiere controlar",
    "wants to access",
    "quiere acceder",
    "solicita acceso",
    "requesting access",
    "grabacion de pantalla",
    "screen recording",
    "accesibilidad",
    "accessibility",
    "privacidad y seguridad",
    "privacy security",
    "permisos del sistema",
    "system permissions",
    "touch id",
    "administrador",
    "administrator password",
    "make changes to your device",
    "haga cambios en el dispositivo",
    "llavero",
    "keychain",
    "controlar este ordenador",
    "control this computer",
    "keystrokes from any application",
    "pulsar teclas",
    "microphone access",
    "acceso al microfono",
    "acceso a la camara",
    "camera access",
    "ubicacion",
    "location access",
    "notificaciones",
    "allow notifications",
    "permitir notificaciones",
    "permitir acceso",
    "allow access",
    "abrir ajustes del sistema",
    "open system settings",
];
const PERMISSION_TERMS: &[&str] = &[
    "permiso",
    "permisos",
    "permission",
    "permissions",
    "permitir",
    "no permitir",
    "allow",
    "dont allow",
    "deny",
    "denegar",
    "autorizar",
    "authorize",
    "confiar",
    "trust",
    "autenticar",
    "authenticate",
    "privacidad",
    "privacy",
    "acceso",
    "access",
];
