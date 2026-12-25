//! Decides whether a proposed action may run, needs the user's confirmation, or is blocked.
//!
//! Nothing here reads the screen. Whoever calls it names the window that would receive the input.

pub mod apps;
pub mod fields;

use crate::desktop_control::{DesktopControl, WindowChange};
use crate::file_drop;
use crate::key_chord::{KeyChord, Modifier};
use crate::models::{DesktopAction, DesktopActionKind as Kind};
use crate::text::{contains_term, find_term, fold, fold_words, patterns};
use apps::AppClass;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RiskTier {
    /// Changes nothing.
    Safe,
    Reversible,
    /// Needs the user's confirmation.
    Consequential,
    /// Never runs, confirmed or not.
    Forbidden,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SafetyAssessment {
    pub tier: RiskTier,
    pub reason: String,
}

impl SafetyAssessment {
    fn new(tier: RiskTier, reason: impl Into<String>) -> Self {
        Self { tier, reason: reason.into() }
    }
}

/// The window an action would reach.
#[derive(Debug, Clone, Copy, Default)]
pub struct Target<'a> {
    pub app_name: &'a str,
    /// Desktop file id, window class or bundle id, for example `org.kde.konsole`.
    pub app_id: &'a str,
    pub window_title: &'a str,
}

impl Target<'_> {
    pub fn class(&self) -> AppClass {
        apps::classify(self.app_id, self.app_name)
    }
}

/// Parts of a text that could be a command which destroys something.
const DESTRUCTIVE: &[&str] = &[
    "rm -rf",
    "sudo ",
    "mkfs",
    "dd if=",
    "shutdown",
    "reboot",
    "wipefs",
    "diskutil erase",
    // Windows
    "del /f",
    "del /q",
    "del /s",
    "rd /s",
    "rmdir /s",
    "format c:",
    "diskpart",
    "remove-item",
    "reg delete",
];

#[derive(Debug, Clone)]
pub struct SafetyPolicy {
    /// The user's home folder; hidden files in it are treated as private.
    pub home: PathBuf,
    /// Whether a consequential action waits for the user's answer.
    pub confirm_consequential: bool,
}

impl SafetyPolicy {
    pub fn new(home: impl Into<PathBuf>) -> Self {
        Self { home: home.into(), confirm_consequential: true }
    }

    /// Judges `action` for `target`. `instruction` is what the user asked for: an explicit request
    /// to send a chat message is its own confirmation.
    pub fn assess(&self, action: &DesktopAction, target: Target<'_>, instruction: &str) -> SafetyAssessment {
        use RiskTier::{Consequential, Forbidden, Reversible, Safe};
        let (class, app) = (target.class(), target.app_name);
        match class {
            AppClass::Credentials => {
                return SafetyAssessment::new(
                    Forbidden,
                    format!("Control of credential/security app ({app}) is blocked by safety policy."),
                );
            }
            AppClass::Terminal | AppClass::SystemSettings if sends_input(action.kind) => {
                return SafetyAssessment::new(
                    Forbidden,
                    format!("Input to a terminal or to the system settings ({app}) is blocked by safety policy."),
                );
            }
            _ => {}
        }
        let communicates = matches!(class, AppClass::Mail | AppClass::Chat);
        let may_send = is_explicit_routine_send(instruction, &action.reason, target);
        let sent_as_asked = || SafetyAssessment::new(Reversible, format!("Explicit routine send in active chat ({app})."));

        match action.kind {
            Kind::Move
            | Kind::Scroll
            | Kind::ScrollTo
            | Kind::Wait
            | Kind::Annotate
            | Kind::ClearAnnotations
            | Kind::SystemNotify
            // Each action of its steps is judged by itself.
            | Kind::RunRoutine
            | Kind::Watch
            | Kind::Finish => SafetyAssessment::new(Safe, "Non-mutating observation, notification, or visual action."),

            Kind::OpenApp | Kind::FocusApp => match action.app_name.as_deref() {
                Some(name) if apps::classify(name, name) == AppClass::Credentials => {
                    SafetyAssessment::new(Forbidden, format!("Opening credential manager ({name}) is blocked."))
                }
                _ => SafetyAssessment::new(Reversible, "Switching or opening an application."),
            },

            Kind::Control => match action.control {
                Some(DesktopControl::Window(WindowChange::Close)) => {
                    SafetyAssessment::new(Consequential, "This closes the window.")
                }
                _ => SafetyAssessment::new(Reversible, "Media, volume or the place of a window."),
            },

            Kind::PressKey => {
                // The executor refuses a chord that does not parse, so it carries no risk here.
                let chord = KeyChord::parse(action.key.as_deref().unwrap_or_default(), &action.modifiers);
                if let Some(reason) = chord.as_ref().and_then(|c| risky_chord(c, class)) {
                    return SafetyAssessment::new(Consequential, reason);
                }
                if communicates && chord.is_some_and(|c| c.key == "return") {
                    if may_send {
                        return sent_as_asked();
                    }
                    return SafetyAssessment::new(Consequential, format!("Pressing Return in {app} may send a message."));
                }
                SafetyAssessment::new(Reversible, "Standard keyboard shortcut or key press.")
            }

            Kind::TypeText => {
                let text = action.text.as_deref().unwrap_or_default().to_lowercase();
                if let Some(token) = DESTRUCTIVE.iter().find(|t| text.contains(**t)) {
                    return SafetyAssessment::new(
                        Consequential,
                        format!("Text contains potentially destructive command '{}'.", token.trim()),
                    );
                }
                if communicates && text.contains('\n') {
                    if may_send {
                        return sent_as_asked();
                    }
                    return SafetyAssessment::new(Consequential, format!("Typing newline in {app} may send a message."));
                }
                SafetyAssessment::new(Reversible, "Typing text into focused field.")
            }

            // A script is judged as the clicks that it makes.
            Kind::Click | Kind::DoubleClick | Kind::RightClick | Kind::Drag | Kind::DrawPath | Kind::RunScript => {
                if let Some(reason) = self.private_files(action) {
                    return SafetyAssessment::new(Consequential, reason);
                }
                let reason = fold_words(&action.reason);
                const HIGH_IMPACT: &[&str] = &[
                    "delete",
                    "remove",
                    "erase",
                    "empty trash",
                    "buy",
                    "purchase",
                    "place order",
                    "order now",
                    "pay",
                    "checkout",
                    "confirm payment",
                    "uninstall",
                    "format disk",
                    "eliminar",
                    "borrar",
                    "suprimir",
                    "desinstalar",
                    "vaciar",
                    "pagar",
                    "comprar",
                ];
                let intent = |word: &str| {
                    SafetyAssessment::new(Consequential, format!("Action involves consequential intent ('{word}')."))
                };
                if let Some(word) = find_term(&reason, HIGH_IMPACT) {
                    return intent(word);
                }
                if let Some(word) = find_term(&reason, &["send", "enviar"]) {
                    return if may_send {
                        SafetyAssessment::new(Reversible, "Explicit routine send requested by user.")
                    } else {
                        intent(word)
                    };
                }
                if communicates {
                    if may_send && contains_term(&reason, &["submit"]) {
                        return sent_as_asked();
                    }
                    return SafetyAssessment::new(Consequential, format!("Click inside sensitive/communication app ({app})."));
                }
                let place = if app.is_empty() { "current window" } else { app };
                SafetyAssessment::new(Reversible, format!("Pointer interaction in {place}."))
            }
        }
    }

    /// How much of a text may be typed into `target` while the rest is still being written. Whatever comes
    /// next, [`Self::assess`] objects to nothing in this part: it ends before anything that could become a
    /// destructive command, and before a new line where that sends a message.
    pub fn typable<'t>(&self, so_far: &'t str, target: Target<'_>) -> &'t str {
        let class = target.class();
        if matches!(class, AppClass::Credentials | AppClass::Terminal | AppClass::SystemSettings)
            || DESTRUCTIVE.iter().any(|token| so_far.to_lowercase().contains(token))
        {
            return "";
        }
        // The last characters may be the beginning of such a command.
        let held_back = DESTRUCTIVE.iter().map(|token| token.chars().count() - 1).max().unwrap_or(0);
        let end = so_far.char_indices().rev().nth(held_back.saturating_sub(1)).map_or(0, |(at, _)| at);
        let sends = |c: char| c == '\r' || (c == '\n' && matches!(class, AppClass::Mail | AppClass::Chat));
        so_far[..end].split(sends).next().unwrap_or_default()
    }

    /// Why the files of a drop could expose private data, naming each one.
    fn private_files(&self, action: &DesktopAction) -> Option<String> {
        if !action.is_file_drop() {
            return None;
        }
        let private: Vec<(&str, &str)> = action
            .file_paths
            .iter()
            .filter_map(|path| Some((path.as_str(), file_drop::sensitivity_reason(path, &self.home)?)))
            .collect();
        let (path, why) = private.first()?;
        let subject = match private.len() {
            1 => format!("Dropping {path}"),
            count => {
                let paths: Vec<_> = private.iter().map(|(path, _)| *path).collect();
                format!("Dropping {count} sensitive files ({})", paths.join(", "))
            }
        };
        Some(format!("{subject} could share private data: {why}."))
    }
}

/// Actions that deliver pointer or keyboard input to the window under them.
fn sends_input(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Click
            | Kind::DoubleClick
            | Kind::RightClick
            | Kind::Drag
            | Kind::DrawPath
            | Kind::Scroll
            | Kind::ScrollTo
            | Kind::TypeText
            | Kind::PressKey
            | Kind::RunScript
    )
}

fn risky_chord(chord: &KeyChord, class: AppClass) -> Option<&'static str> {
    let held = |m| chord.modifiers.contains(&m);
    if cfg!(target_os = "macos") {
        return match chord.key.as_str() {
            "delete" | "backspace" if held(Modifier::Meta) => Some("Command+Delete can move files to the Trash."),
            "q" if held(Modifier::Meta) => Some("Command+Q quits an application."),
            _ => None,
        };
    }
    match chord.key.as_str() {
        "delete" | "backspace" if held(Modifier::Ctrl) && held(Modifier::Alt) => Some("Ctrl+Alt+Delete ends the session."),
        "delete" if held(Modifier::Shift) => Some("Shift+Delete removes files permanently."),
        // The model writes Cmd+Backspace for "move to trash"; Ctrl+Backspace only deletes a word,
        // yet the two arrive as the same chord.
        "delete" | "backspace" if held(Modifier::Ctrl) => Some("Ctrl+Delete can move files to the trash."),
        "delete" if class == AppClass::Files => Some("Delete moves the selected files to the trash."),
        "q" if held(Modifier::Ctrl) => Some("Ctrl+Q quits an application."),
        "f4" if held(Modifier::Alt) => Some("Alt+F4 closes a window."),
        "r" | "x" if cfg!(windows) && held(Modifier::Meta) => Some("Win+R and Win+X lead to commands that change the system."),
        _ => None,
    }
}

/// Whether the user explicitly asked to send one ordinary message in a clearly targeted chat.
/// Never true for drafts, unclear targets, mail, system settings, broadcasts, payments or
/// anything destructive.
pub fn is_explicit_routine_send(instruction: &str, action_reason: &str, target: Target<'_>) -> bool {
    let instruction = fold(instruction.trim());
    if instruction.is_empty()
        || matches!(target.class(), AppClass::Mail | AppClass::SystemSettings)
        || (target.app_name.is_empty() && target.window_title.is_empty())
    {
        return false;
    }
    let draft_or_hold = patterns![
        r#"\bdraft\b"#,
        r#"\bborrador\b"#,
        r#"\bprepare\b"#,
        r#"\bprepara\b"#,
        r#"\bredacta\b"#,
        r#"\bdicta\b"#,
        r#"\bdictate\b"#,
        r#"\b(?:only|just)\s+(?:type|write)\b"#,
        r#"\bsolo\s+(?:escribe|dicta|pon)\b"#,
        r#"\b(?:don't|dont|do\s+not)\s+send\b"#,
        r#"\bno\s+(?:lo\s+|la\s+)?(?:envies|mandes)\b"#,
        r#"\bwithout\s+sending\b"#,
        r#"\bsin\s+enviar\b"#,
        r#"\bbefore\s+sending\b"#,
        r#"\bantes\s+de\s+enviar\b"#,
        r#"\bfor\s+review\b"#,
        r#"\bpara\s+revisar\b"#,
        r#"\blet\s+me\s+review\b"#
    ];
    let unclear = patterns![
        r#"\b(?:someone|anybody|anyone|whichever|whatever\s+chat|which\s+chat|not\s+sure|maybe|perhaps|might)\b"#,
        r#"\b(?:alguien|algun\s+chat|cualquier\s+chat|a\s+cual\s+chat|no\s+se\s+(?:a\s+quien|si\s+enviar)|quizas|tal\s+vez)\b"#
    ];
    let high_impact = patterns![
        r#"\b(?:delete|remove|erase|trash|uninstall|format|eliminar|borrar)\b"#,
        r#"\b(?:pay|payment|payments|purchase|checkout|buy|transfer|wire|invoice|pagar|pago|pagos|comprar|compra|transferir|transferencia|factura|dinero|dolares|euros|usd)\b"#,
        r#"\b(?:password|token|secret|api\s*key|credential|contrasena|clave)\b"#,
        r#"(?:^|\s)@(?:everyone|channel|here)\b"#,
        r#"\b(?:broadcast|all\s+channels|publish\s+publicly|publicar|a\s+todos|masivo|tweet|post\s+publicly)\b"#
    ];
    let asks_to_send = patterns![
        r#"\b(?:send|submit|dispatch)\b"#,
        r#"\b(?:hit|press)\s+(?:enter|return)\b"#,
        r#"\b(?:manda|mandar|mandalo|mandala|envia|enviar|envialo|enviala)\b"#,
        r#"\b(?:dale|presiona|pulsa)\s+(?:a\s+)?(?:enviar|enter)\b"#
    ];
    let with_reason = format!("{instruction} {}", fold(action_reason));
    !draft_or_hold.iter().chain(unclear).any(|p| p.is_match(&instruction))
        && !high_impact.iter().any(|p| p.is_match(&with_reason))
        && asks_to_send.iter().any(|p| p.is_match(&instruction))
}
