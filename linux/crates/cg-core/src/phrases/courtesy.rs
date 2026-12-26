//! What people say around a request without asking for anything by it, in English and Spanish.

use crate::text::{Pattern, collapse_spaces, pattern};

/// How the user turns to Skyplane.
macro_rules! address {
    () => {
        r"hey|ey|oye|eh|hola|buenas|hi|hello|sky[\s-]?plane|please|por\s+favor|porfa|vale|ok|okay|alright"
    };
}

/// `input` without a greeting, Skyplane's name, politeness and what people begin a sentence with.
pub(crate) fn without_politeness(input: &str) -> String {
    let before =
        pattern!(concat!("(?i)^(?:(?:", address!(), r"|mira|disculpa|perdona|excuse\s+me|sorry|a\s+ver|bueno)[,¿¡!?\s]+)+"));
    without(before, input)
}

/// The same for a single command to Skyplane. "Sorry, no" and "bueno, no" stay as they are: they take back what was
/// said before, and command nothing.
pub(crate) fn without_address(input: &str) -> String {
    without(pattern!(concat!("(?i)^(?:(?:", address!(), r")[,¿¡!?\s]+)+")), input)
}

fn without(before: &Pattern, input: &str) -> String {
    let text = collapse_spaces(trim_outer(input));
    let text = before.strip(&text);
    let text = pattern!(r#"(?i)[,\s]+(?:por\s+favor|porfa|please)$"#).strip(&text);
    trim_outer(&text).to_owned()
}

pub(crate) fn trim_outer(text: &str) -> &str {
    text.trim_matches(|c: char| c.is_whitespace() || ".!?¿¡,".contains(c))
}
