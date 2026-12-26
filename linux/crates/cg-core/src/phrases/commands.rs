//! Spoken phrases that steer Skyplane itself instead of the desktop, in English and Spanish.

use super::courtesy::without_address;
use crate::text::fold_reply;
use crate::voice_sleep::should_stop_voice;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Command {
    ShareScreen,
    StopSharing,
    Cancel,
    /// Turn off the microphone.
    StopListening,
    /// Go on by typing.
    Type,
}

const PHRASES: &[(Command, &[&str])] = &[
    (
        Command::ShareScreen,
        &[
            "compartir pantalla",
            "comparte pantalla",
            "comparte mi pantalla",
            "comparte la pantalla",
            "compartir mi pantalla",
            "compartir la pantalla",
            "activar compartir pantalla",
            "activa compartir pantalla",
            "empezar a compartir pantalla",
            "empieza a compartir pantalla",
            "share screen",
            "share my screen",
            "start sharing",
        ],
    ),
    (
        Command::StopSharing,
        &[
            "dejar de compartir",
            "deja de compartir",
            "dejar de compartir pantalla",
            "deja de compartir pantalla",
            "deja de ver mi pantalla",
            "deja de ver la pantalla",
            "no compartas pantalla",
            "no compartas mi pantalla",
            "no compartir pantalla",
            "no compartir",
            "no compartas",
            "para de compartir",
            "para de compartir pantalla",
            "stop sharing",
            "stop sharing screen",
        ],
    ),
    (
        Command::Cancel,
        &[
            "cancel",
            "cancel action",
            "cancelar",
            "cancela",
            "cancelar accion",
            "cancelar la accion",
            "cancela la accion",
            "stop",
            "para",
            "detente",
            "no",
            "no confirmo",
            "no permitir",
            "no permitas",
            "denegar",
            "deniega",
            "rechazar",
            "rechaza",
            "abortar",
            "aborta",
            "no gracias",
        ],
    ),
    (Command::Type, &["open keyboard", "text mode", "start typing", "escribir", "abre el teclado", "modo texto"]),
];

/// `None` for anything that is not exactly one of the phrases, apart from politeness around it. Only what turns off the
/// microphone can be said in more ways.
pub(crate) fn command(text: &str) -> Option<Command> {
    if should_stop_voice(text) {
        return Some(Command::StopListening);
    }
    // Speech recognition can end a command as if it broke off.
    let text = text.trim_end_matches(|c: char| !c.is_alphanumeric());
    let phrase = fold_reply(&without_address(text));
    let phrase = phrase.trim_matches(|c: char| !c.is_alphanumeric());
    PHRASES.iter().find(|(_, phrases)| phrases.contains(&phrase)).map(|(command, _)| *command)
}

#[test]
fn the_name_may_be_heard_as_two_words() {
    for text in [
        "Skyplane, share my screen",
        "Hey Sky plane, share my screen please",
        "sky-plane, share my screen",
        "Hello, share my screen",
    ] {
        assert_eq!(command(text), Some(Command::ShareScreen), "{text}");
    }
    assert_eq!(command("Sky, share my screen"), None);
}

#[test]
fn a_command_may_break_off_but_an_apology_makes_none() {
    for text in ["Cancel, please…", "OK, stop -", "cancela, por favor..."] {
        assert_eq!(command(text), Some(Command::Cancel), "{text}");
    }
    for text in ["Sorry, no", "bueno, no", "perdona, no"] {
        assert_eq!(command(text), None, "{text}");
    }
}
