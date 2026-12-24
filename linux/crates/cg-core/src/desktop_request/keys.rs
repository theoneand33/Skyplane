//! Recognises a request to press keys by their names, such as "press ctrl shift T" or "pulsa intro".

use crate::key_chord::{KeyChord, Modifier};
use crate::text::{fold_words, pattern, patterns};

pub(super) fn parse(request: &str) -> Option<KeyChord> {
    let folded = fold_words(request);
    let said = pattern!(r#"^(?:press|hit|pulsa|pulsar|presiona|presionar) (.+)$"#).capture(&folded)?;
    let called_key =
        patterns![r#"^the (.+) keys?$"#, r#"^(?:la |las )?teclas? (.+)$"#].iter().find_map(|form| form.capture(said));
    let mut rest = called_key.unwrap_or_else(|| said.strip_prefix("the ").unwrap_or(said));
    let mut modifiers = std::collections::BTreeSet::new();
    while let Some((first, after)) = rest.split_once(' ')
        && let Some(held) = modifier(first)
    {
        modifiers.insert(held);
        rest = after;
    }
    // Alone, "delete", "back" or "5" is as likely the name of a button.
    let is_surely_key = called_key.is_some() || !modifiers.is_empty();
    let key = match UNMISTAKABLE
        .iter()
        .chain(is_surely_key.then_some(OTHERS).into_iter().flatten())
        .find(|(_, names)| names.contains(&rest))
    {
        Some((key, _)) => key,
        None if is_surely_key || pattern!(r#"^f ?\d+$"#).is_match(rest) => rest,
        None => return None,
    };
    // Folding turns "ñ" into "n", which is another key.
    let is_as_said = |key: &str| request.to_lowercase().split(|c: char| !c.is_alphanumeric()).any(|word| word == key);
    (key.len() > 1 || is_as_said(key)).then_some(())?;
    Some(KeyChord { modifiers, ..KeyChord::parse(key, &[])? })
}

/// "Option" is missing, because "press option B" can be about an answer to choose.
fn modifier(name: &str) -> Option<Modifier> {
    match name {
        "option" => None,
        "comando" => Some(Modifier::MAIN),
        "mayus" | "mayusculas" => Some(Modifier::Shift),
        name => Modifier::parse(name),
    }
}

type Names = (&'static str, &'static [&'static str]);

/// Keys whose names, folded, mean nothing else after "press".
const UNMISTAKABLE: &[Names] = &[
    ("return", &["enter", "return", "intro"]),
    ("tab", &["tab", "tabulador"]),
    ("space", &["space", "space bar", "spacebar", "espacio", "barra espaciadora", "barra de espacio"]),
    ("backspace", &["backspace", "retroceso"]),
    ("escape", &["escape", "esc"]),
    ("up", &["up arrow", "arrow up", "flecha arriba", "flecha hacia arriba"]),
    ("down", &["down arrow", "arrow down", "flecha abajo", "flecha hacia abajo"]),
    ("left", &["left arrow", "arrow left", "flecha izquierda"]),
    ("right", &["right arrow", "arrow right", "flecha derecha"]),
    ("pageup", &["page up"]),
    ("pagedown", &["page down"]),
];

/// The key that a Mac labels "delete" is Backspace. "Suprimir" can be either key there, so the model decides.
const DELETE: Names = if cfg!(target_os = "macos") { ("backspace", &["delete"]) } else { ("delete", &["supr", "suprimir"]) };

/// Further names of keys, besides those that [`KeyChord`] knows.
const OTHERS: &[Names] = &[
    DELETE,
    ("home", &["inicio"]),
    ("end", &["fin"]),
    ("up", &["arriba"]),
    ("down", &["abajo"]),
    ("left", &["izquierda"]),
    ("right", &["derecha"]),
];
