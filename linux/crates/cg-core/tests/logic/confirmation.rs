use cg_core::confirmation::{ConfirmationReply, ConfirmationReply::*, classify, looks_spanish, prompt_hint};
use cg_core::models::{ConfirmationSubject, DesktopAction, DesktopActionKind, PendingConfirmation};
use cg_core::voice_sleep::should_stop_voice;

fn assert_all(replies: &[&str], expected: ConfirmationReply) {
    let action = DesktopAction { reason: "Send message in Mail".into(), ..DesktopAction::new(DesktopActionKind::Click) };
    let risk_reason = "Sending message requires confirmation.".into();
    let subject = ConfirmationSubject::Action { action, risk_reason, target_app: "Mail".into() };
    let pending = PendingConfirmation { id: "1".into(), subject };
    for reply in replies {
        assert_eq!(classify(reply, Some(&pending)), expected, "{reply}");
    }
}

#[test]
fn approvals_in_both_languages() {
    assert_all(
        &[
            "dale hazlo",
            "sí",
            "sí dale",
            "hágale de una",
            "hazlo ya porfa",
            "claro, envíalo",
            "húndelo",
            "yes",
            "yeah go ahead",
            "go for it",
            "do it",
            "just do it",
            "let's do it",
            "sounds good",
            "sure thing",
            "uh-huh",
            "yep send it",
            "all good",
            "you're good",
            "ok confirm",
            "no problem, send it",
            "no hay problema, hazlo",
            "sí, manda el correo en Mail",
            "yes go ahead and send that message please",
        ],
        Approve,
    );
}

#[test]
fn any_denial_or_hesitation_blocks_the_action() {
    assert_all(
        &[
            "no",
            "mejor no",
            "espérate",
            "cancela",
            "no lo hagas",
            "para",
            "wait a second",
            "hold on",
            "hold up",
            "not yet",
            "not now",
            "don't do it",
            "never mind",
            "scratch that",
            "skip it",
            "cancel",
            "no envíes eso",
            "sí pero no",
            "todavía no",
        ],
        Deny,
    );
}

#[test]
fn an_approval_with_another_order_is_a_new_instruction() {
    assert_all(
        &[
            "abre Spotify",
            "sí, mejor abre Chrome y busca noticias",
            "busca Karol G en YouTube",
            "yes open Chrome instead",
            "actually search YouTube",
            "go ahead and open Finder",
            "",
        ],
        NewInstruction,
    );
}

#[test]
fn unclear_replies_are_asked_again() {
    assert_all(
        &["maybe", "not sure", "I don't know", "hmm", "depends", "quizás", "tal vez", "no sé", "puede ser", "depende", "a ver"],
        Ambiguous,
    );
}

#[test]
fn more_steps_are_allowed_in_both_languages() {
    let subject = ConfirmationSubject::MoreSteps { count: 14, reason: "Last step: Opening Spotify".into() };
    let pending = PendingConfirmation { id: "1".into(), subject };
    for (reply, expected) in [
        ("yes", Approve),
        ("continue", Approve),
        ("keep going", Approve),
        ("yes, more steps", Approve),
        ("yes, 14 more steps", Approve),
        ("14 more", Approve),
        ("yes, fourteen more steps", Approve),
        ("sí, catorce más", Approve),
        ("yes, 50 more steps", NewInstruction),
        ("sí, más pasos", Approve),
        ("no", Deny),
        ("no more steps", Deny),
        ("yes, open Spotify", NewInstruction),
        ("send the email", NewInstruction),
        ("go to the file", NewInstruction),
        ("close the task", NewInstruction),
    ] {
        assert_eq!(classify(reply, Some(&pending)), expected, "{reply}");
    }
}

#[test]
fn the_question_follows_the_users_language() {
    assert!(looks_spanish("manda este prompt por favor", false));
    assert!(!looks_spanish("please send this prompt now", true));
    assert!(looks_spanish("ok", true) && !looks_spanish("ok", false));
    assert_eq!(prompt_hint(true, false), "¿Continuar? Sí o no");
    assert_eq!(prompt_hint(false, true), "Not clear. Continue? Yes or no");
}

#[test]
fn voice_mode_ends_only_when_skyplane_is_meant() {
    for phrase in [
        "apágate",
        "apágate ya porfa",
        "quita el modo de voz",
        "desactiva el micro",
        "deja de escuchar",
        "duérmete",
        "silénciate",
        "hasta luego",
        "turn off",
        "turn yourself off",
        "turn off the mic please",
        "shut down",
        "shut off",
        "stop listening",
        "pause voice mode",
        "go to sleep",
        "stand down",
        "mute yourself",
        "mute the microphone",
        "exit voice mode",
        "disable voice",
        "i'm done",
        "that's all",
        "okay goodbye",
        "bye-bye",
        "mute Skyplane",
        "Mute Sky plane.",
        "hey sky-plane, stop listening",
        "Skyplane, sleep",
    ] {
        assert!(should_stop_voice(phrase), "{phrase}");
    }
    for phrase in [
        "apaga el Mac",
        "apaga la música",
        "para Spotify",
        "cierra Chrome",
        "abre YouTube",
        "apaga las notificaciones",
        "quita esa ventana",
        "turn off the Mac",
        "turn off Wi-Fi",
        "turn off the lights",
        "mute",
        "mute YouTube",
        "mute volume",
        "stop",
        "close Safari",
        "stop music",
        "close the plane",
        "mute the sky",
        "",
    ] {
        assert!(!should_stop_voice(phrase), "{phrase}");
    }
}
