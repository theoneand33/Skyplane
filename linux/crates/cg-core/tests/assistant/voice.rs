//! Listening, and what spoken words do.

use crate::support::*;
use crate::world::*;
use cg_core::assistant::{Cue, Microphone, Order, Page, SharingState, Signal, View};
use cg_core::key_chord::Modifier;
use cg_core::memory::LogKind;
use cg_core::models::{AssistantState, DesktopActionKind as Kind};
use cg_core::ports::VoiceEvent;
use cg_core::vad::VadEvent;

fn is_listening(state: &AssistantState) -> bool {
    matches!(state, AssistantState::Listening { .. })
}

/// Waits for so long that it has to be interrupted.
fn endless() -> Setup {
    world(Model::script(vec![check(vec![wait(5_000)])]))
}

#[tokio::test(start_paused = true)]
async fn a_spoken_instruction_is_carried_out_and_listening_goes_on() {
    let mut user = user(world(Model::script(vec![say("It is noon.", done(vec![]))])));
    user.starts_listening().await;
    user.says("What time is it?");
    user.signal(|signal| *signal == Signal::Cue(Cue::Done)).await;
    let view = user.view_until(|view| is_listening(&view.state)).await;
    assert_eq!((view.microphone, view.sharing), (Microphone::On, SharingState::On));
    assert_eq!(user.world.model.contexts.lock().unwrap()[0].user_instruction, "What time is it?");
    assert_eq!(user.world.engine.metrics().voice_to_intent.count, 1);
}

#[tokio::test(start_paused = true)]
async fn new_speech_interrupts_the_turn() {
    let mut user = user(endless());
    user.starts_listening().await;
    user.says("Wait for it");
    until(|| user.world.desktop.count(Kind::Wait) == 1).await;
    user.voice.starts_speaking();
    user.signal(|signal| *signal == Signal::Clear).await;
    user.view_until(|view| is_listening(&view.state)).await;
    until(|| *user.world.desktop.released.lock().unwrap() > 0).await;
}

#[tokio::test(start_paused = true)]
async fn the_words_appear_while_they_are_spoken() {
    let user = user(world(Model::script(vec![done(vec![])])));
    user.starts_listening().await;
    user.voice.starts_speaking();
    user.voice.send(VoiceEvent::Speech(VadEvent::Preview(user.voice.sound("Open the"))));
    let shows = |text: &'static str| move |state: &AssistantState| state.label() == text;
    user.view_until(|view| shows("Open the")(&view.state)).await;
}

#[tokio::test(start_paused = true)]
async fn text_made_early_is_used_when_nothing_more_was_said() {
    for (changed, transcriptions) in [(false, 1), (true, 2)] {
        let mut user = user(world(Model::script(vec![done(vec![])])));
        user.starts_listening().await;
        user.voice.starts_speaking();
        let sound = user.voice.sound("Hello there");
        user.voice.send(VoiceEvent::Speech(VadEvent::EndpointCandidate(sound.clone())));
        let rest: &[f32] = if changed { &[0.5] } else { &[] };
        user.voice.finishes([&sound, rest].concat());
        user.signal(|signal| *signal == Signal::Cue(Cue::Done)).await;
        assert_eq!(user.voice.transcriptions(), transcriptions);
    }
}

#[tokio::test(start_paused = true)]
async fn less_silence_is_enough_after_a_whole_instruction() {
    for (said, ends) in [("Click Save.", 1), ("Click Save and", 0), ("Type hello", 0), ("Write a poem.", 0)] {
        let user = user(world(Model::script(vec![done(vec![])])));
        user.starts_listening().await;
        user.voice.starts_speaking();
        user.voice.send(VoiceEvent::Speech(VadEvent::EndpointCandidate(user.voice.sound(said))));
        until(|| user.voice.transcriptions() == 1).await;
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert_eq!(user.voice.expected_ends(), ends, "{said}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_preview_does_not_hold_up_the_end_of_the_speech() {
    let user = user(world(Model::script(vec![done(vec![])])));
    user.starts_listening().await;
    user.voice.starts_speaking();
    user.voice.hold();
    user.voice.send(VoiceEvent::Speech(VadEvent::Preview(user.voice.sound("Open the"))));
    until(|| user.voice.transcriptions() == 1).await;
    user.voice.send(VoiceEvent::Speech(VadEvent::EndpointCandidate(user.voice.sound("Open the door"))));
    until(|| user.voice.cancelled() == 1).await;
}

#[tokio::test(start_paused = true)]
async fn a_sentence_is_sent_once_to_those_who_charge_for_it() {
    let mut user = user(world(Model::script(vec![done(vec![])])));
    user.voice.take_only_finished();
    user.starts_listening().await;
    user.voice.starts_speaking();
    let sound = user.voice.sound("Open the door");
    user.voice.send(VoiceEvent::Speech(VadEvent::Preview(sound.clone())));
    user.voice.send(VoiceEvent::Speech(VadEvent::EndpointCandidate(sound.clone())));
    user.voice.finishes(sound);
    user.signal(|signal| *signal == Signal::Cue(Cue::Done)).await;
    assert_eq!(user.voice.transcriptions(), 1);
}

#[tokio::test(start_paused = true)]
async fn the_user_learns_why_there_is_no_text() {
    let user = user(quitting_twice());
    user.starts_listening().await;
    user.says("Quit both");
    let question = user.view_until(|view| view.confirmation.is_some()).await.confirmation;
    user.voice.fail("Groq does not accept the API key.");
    let is_told = |view: &View| view.notice.as_deref() == Some("Groq does not accept the API key.");
    user.says("Yes");
    assert_eq!(user.view_until(is_told).await.confirmation, question);
    user.order(Order::Answer { id: question.unwrap().request.id, approved: false });
    user.view_until(|view| view.confirmation.is_none() && is_listening(&view.state)).await;
    user.order(Order::DismissNotice);
    user.view_until(|view| view.notice.is_none()).await;
    user.says("Open my calendar");
    assert!(is_listening(&user.view_until(is_told).await.state));
}

#[tokio::test(start_paused = true)]
async fn the_history_has_everything_that_was_heard_or_written_once() {
    let mut user = careful_user(world(Model::script(vec![done(vec![click(10.0, 20.0)])])));
    let log = |user: &User| {
        let entries = user.world.memory.action_log().unwrap().into_iter().rev();
        entries.map(|entry| (entry.kind, entry.text)).collect::<Vec<_>>()
    };
    user.order(Order::Submit("Open the draft".into()));
    user.view_until(|view| view.request.is_some()).await;
    user.order(Order::ShareScreen(Some("Open the draft".into())));
    user.signal(|signal| *signal == Signal::Cue(Cue::Done)).await;
    user.starts_listening().await;
    user.says("...");
    user.says("Cancel");
    until(|| log(&user).len() == 3).await;
    use LogKind::{Action, Asked, Heard};
    let expected = [(Asked, "Open the draft"), (Action, "Clicked"), (Heard, "Cancel")];
    assert_eq!(log(&user), expected.map(|(kind, text)| (kind, text.to_owned())));
}

#[tokio::test(start_paused = true)]
async fn the_history_has_pinned_and_repeated_instructions() {
    let user = user(world(Model::script(vec![done(vec![]), done(vec![])])));
    let count = || user.world.memory.action_log().unwrap().iter().filter(|entry| entry.text == "Open my calendar").count();
    user.order(Order::Run("Open my calendar".into()));
    until(|| count() == 1).await;
    user.order(Order::Repeat);
    until(|| count() == 2).await;
}

#[tokio::test(start_paused = true)]
async fn a_cough_is_no_instruction() {
    let user = user(world(Model::script(vec![done(vec![])])));
    user.starts_listening().await;
    user.says("...");
    until(|| user.voice.transcriptions() == 1).await;
    user.view_until(|view| is_listening(&view.state)).await;
    assert_eq!(user.world.model.calls(), 0);
}

#[tokio::test(start_paused = true)]
async fn cancel_keeps_listening_and_stop_listening_does_not() {
    let user = user(endless());
    user.starts_listening().await;
    user.says("Oye, cancela por favor");
    until(|| user.voice.transcriptions() == 1).await;
    let view = user.view_until(|view| is_listening(&view.state)).await;
    assert_eq!((view.microphone, user.world.model.calls()), (Microphone::On, 0));
    user.says("Stop listening");
    let view = user.view_until(|view| view.microphone == Microphone::Off).await;
    assert_eq!((view.state, view.sharing), (AssistantState::Idle, SharingState::Off));
    assert!(!user.voice.is_listening());
}

#[tokio::test(start_paused = true)]
async fn one_can_go_on_by_typing() {
    let user = user(world(Model::script(vec![done(vec![])])));
    user.starts_listening().await;
    user.says("Start typing");
    let view = user.view_until(|view| view.page == Some(Page::Composer)).await;
    assert_eq!(view.microphone, Microphone::Off);
}

#[tokio::test(start_paused = true)]
async fn the_shortcut_sends_off_a_sentence_and_stops_in_silence() {
    let user = user(world(Model::script(vec![done(vec![])])));
    user.starts_listening().await;
    user.voice.is_saying("Hello");
    user.order(Order::ToggleVoice);
    until(|| user.world.model.calls() == 1).await;
    assert_eq!(user.view().microphone, Microphone::On);
    user.order(Order::ToggleVoice);
    user.view_until(|view| view.microphone == Microphone::Off).await;
}

#[tokio::test(start_paused = true)]
async fn a_microphone_that_fails_is_reported_and_nothing_stays_shared() {
    let user = user(world(Model::script(vec![done(vec![])])));
    user.voice.break_down();
    user.order(Order::ToggleVoice);
    let view = user.view_until(|view| view.notice.is_some()).await;
    assert_eq!((view.notice.as_deref(), view.microphone), (Some("No microphone."), Microphone::Off));
    assert_eq!(view.sharing, SharingState::Off);
    until(|| user.desktop.stops() == 1).await;
}

#[tokio::test(start_paused = true)]
async fn losing_the_microphone_ends_the_session() {
    let user = user(world(Model::script(vec![done(vec![])])));
    user.starts_listening().await;
    user.voice.send(VoiceEvent::Lost);
    let view = user.view_until(|view| view.microphone == Microphone::Off).await;
    assert_eq!(view.notice.unwrap(), "Microphone unavailable. Check your audio input.");
}

#[tokio::test(start_paused = true)]
async fn a_subscription_model_looks_at_the_screen_only_while_listening() {
    let user = start(world(Model::script(vec![done(vec![])])), true);
    user.order(Order::ShareScreen(None));
    user.view_until(|view| view.sharing == SharingState::On).await;
    tokio::time::sleep(ms(50)).await;
    assert_eq!(user.world.model.calls(), 0);
    user.starts_listening().await;
    until(|| user.world.model.calls() == 1).await;
}

// Confirmations

fn quitting_twice() -> Setup {
    world(Model::script(vec![
        check(vec![press("q", &[Modifier::MAIN_NAME])]),
        done(vec![press("q", &[Modifier::MAIN_NAME, "shift"])]),
    ]))
    .on_action(|_, screen| screen.window_title = "Another window".into())
}

#[tokio::test(start_paused = true)]
async fn yes_and_no_answer_the_question() {
    for (answer, pressed) in [("Yes, go ahead", 1), ("No", 0)] {
        let user = user(world(Model::script(vec![done(vec![press("q", &[Modifier::MAIN_NAME])])])));
        user.starts_listening().await;
        user.says("Quit");
        let view = user.view_until(|view| view.confirmation.is_some()).await;
        assert_eq!((view.page, view.confirmation.unwrap().question), (None, "Continue? Yes or no"));
        user.says(answer);
        user.view_until(|view| view.confirmation.is_none() && is_listening(&view.state)).await;
        assert_eq!(user.world.desktop.count(Kind::PressKey), pressed, "{answer}");
    }
}

#[tokio::test(start_paused = true)]
async fn an_unclear_answer_is_asked_again_in_the_language_of_the_user() {
    let user = user(world(Model::script(vec![done(vec![press("q", &[Modifier::MAIN_NAME])])])));
    user.starts_listening().await;
    user.says("Cierra el programa por favor");
    let view = user.view_until(|view| view.confirmation.is_some()).await;
    assert_eq!(view.confirmation.unwrap().question, "¿Continuar? Sí o no");
    user.says("No sé");
    let asked_again = |question: &str| question == "No quedó claro. ¿Continuar? Sí o no";
    user.view_until(|view| view.confirmation.as_ref().is_some_and(|c| asked_again(c.question))).await;
    assert_eq!(user.world.desktop.count(Kind::PressKey), 0);
}

#[tokio::test(start_paused = true)]
async fn another_instruction_drops_the_question() {
    let model = Model::answering(|context| {
        let quit = context.user_instruction == "Quit";
        Ok(if quit { done(vec![press("q", &[Modifier::MAIN_NAME])]) } else { say("Opened.", done(vec![])) })
    });
    let mut user = user(world(model));
    user.starts_listening().await;
    user.says("Quit");
    user.view_until(|view| view.confirmation.is_some()).await;
    user.says("Open my calendar instead");

    user.signal(|signal| *signal == Signal::Say("Opened.".into())).await;
    assert_eq!(user.world.desktop.count(Kind::PressKey), 0);
}

#[tokio::test(start_paused = true)]
async fn a_yes_said_before_the_question_does_not_count() {
    let user = user(quitting_twice());
    user.starts_listening().await;
    user.says("Quit both");
    let first = user.view_until(|view| view.confirmation.is_some()).await.confirmation.unwrap().request.id;
    user.voice.hold();
    user.says("Yes");
    until(|| user.voice.transcriptions() == 2).await;
    user.order(Order::Answer { id: first.clone(), approved: true });
    let is_next = |id: &str| id != first;
    let view = user.view_until(|view| view.confirmation.as_ref().is_some_and(|c| is_next(&c.request.id))).await;
    user.voice.release();
    // The late "yes" was heard when a cough after it was.
    user.says("...");
    until(|| user.voice.transcriptions() == 3).await;
    tokio::time::sleep(ms(200)).await;
    assert_eq!(user.view().confirmation, view.confirmation);
    assert_eq!(user.world.desktop.count(Kind::PressKey), 1);
}

#[tokio::test(start_paused = true)]
async fn what_was_heard_can_be_corrected_before_it_is_carried_out() {
    // A sentence that breaks off waits for its end, and then it is looked over like any other.
    for (said, heard) in [("Open the daft", "Open the daft"), ("Write an email to...", "Write an email to")] {
        let mut user = user(world(Model::script(vec![done(vec![])])));
        user.order(Order::ReviewSpeech(true));
        user.starts_listening().await;
        user.voice.starts_speaking();
        // It is not begun ahead of time either.
        user.voice.send(VoiceEvent::Speech(VadEvent::Preview(user.voice.sound(said))));
        user.voice.send(VoiceEvent::Speech(VadEvent::EndpointCandidate(user.voice.sound(said))));
        user.voice.finishes(user.voice.sound(said));
        let view = user.view_until(|view| view.page == Some(Page::Composer)).await;
        assert_eq!((view.microphone, view.state), (Microphone::Off, AssistantState::Idle));
        assert!(user.signals().contains(&Signal::Heard(heard.into())));
        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        assert_eq!(user.world.model.calls(), 0);
        user.order(Order::Submit("Open the draft".into()));
        until(|| user.world.model.calls() == 1).await;
        assert_eq!(user.world.model.contexts.lock().unwrap()[0].user_instruction, "Open the draft");
    }
}

#[tokio::test(start_paused = true)]
async fn answers_and_commands_are_not_looked_over() {
    let user = user(world(Model::script(vec![done(vec![press("q", &[Modifier::MAIN_NAME])])])));
    user.order(Order::ReviewSpeech(true));
    user.order(Order::Submit("Quit".into()));
    user.view_until(|view| view.confirmation.is_some()).await;
    user.order(Order::PressTalk { release_follows: true });
    user.view_until(|view| view.microphone == Microphone::On).await;
    user.voice.is_saying("Yes");
    user.order(Order::ReleaseTalk { held: ms(900) });
    until(|| user.world.desktop.kinds() == [Kind::PressKey]).await;
}
