//! Requests to go on with what was cut off, in English and Spanish.

use crate::text::{fold_reply, pattern};

/// The words that ask to go on, for the beginning of a pattern.
macro_rules! go_on {
    () => {
        r"^(?:(?:hey|ey|oye|sky ?plane|please|por favor|porfa|ok|okay|yes|si|now|ahora|can you|could you|puedes|podrias)[,\s]+)*(?:continue|continua|continuar|go on|keep going|carry on|resume|proceed|pick up where|sigue|seguir|retoma|retomar|retomalo)"
    };
}

/// Whether the user asks to go on with what was cut off, and names nothing else. "Continue with the second
/// one" does, "continue with Google" and "resume the video" do not.
pub(crate) fn goes_on(instruction: &str) -> bool {
    pattern!(
        concat!(go_on!(), r"(?:$|[,.\s]+(?:please|por favor|porfa|now|ahora|(?:with|con) (?:the (?:task|rest|first|second|third|next|last|other)|it|that|this|what|eso|esto|la tarea|lo|el resto)|where|donde|from where|desde donde|what|lo que|but|pero|it|that|this|eso|esto|the task|la tarea|working|trabajando|you left off)\b)")
    )
    .find(&fold_reply(instruction))
    .is_some()
}

/// Whether a request to go on says nothing about what to do, unlike "go on, but use blue".
pub(crate) fn adds_nothing(request: &str) -> bool {
    pattern!(concat!(
        go_on!(),
        r"(?:[,.\s]+(?:please|por favor|porfa|now|ahora|it|that|this|with it|with that|with this|eso|esto|con eso|con esto|the task|la tarea|working|trabajando|(?:from )?where (?:you|we|i) (?:left|stopped)(?: off)?|donde lo dejaste|you left off))*$"
    ))
    .find(&fold_reply(request))
    .is_some()
}

#[cfg(test)]
mod tests {
    use super::goes_on;

    #[test]
    fn only_a_request_to_go_on_means_the_work_from_before() {
        for text in [
            "Continue",
            "continue.",
            "Continúa, please continue",
            "Please keep going!",
            "Continue where you left off",
            "OK, carry on with the second one",
            "Continue with the rest",
            "Could you resume",
            "Skyplane, go on, but use blue",
            "Sigue con eso",
            "Retómalo",
        ] {
            assert!(goes_on(text), "{text}");
        }
        for text in [
            "Resume the video",
            "Open my resume",
            "Continue watching the film",
            "Continue with Google",
            "Go on and open Firefox",
            "Go on Reddit",
            "Don't continue",
            "",
        ] {
            assert!(!goes_on(text), "{text}");
        }
    }
}
