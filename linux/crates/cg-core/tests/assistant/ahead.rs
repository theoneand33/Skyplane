//! What begins while the user is still speaking.

use crate::support::*;
use crate::world::*;
use cg_core::assistant::{Cue, Order, SharingState, Signal};
use cg_core::key_chord::Modifier;
use cg_core::models::AssistantState;
use cg_core::ports::VoiceEvent;
use cg_core::vad::VadEvent;
use std::time::Duration;

const RELEASE: Order = Order::ReleaseTalk { held: Duration::from_secs(1) };
const OPENING: &str = "Open Firefox and search for";

/// Types which application it sees.
fn witness() -> Setup {
    world(Model::answering(|context| Ok(done(vec![type_text(&context.frame.frontmost_app)]))))
        .with_apps()
        .config(|config| config.max_questions_ahead = 2)
}

async fn holds_the_key(user: &User) {
    user.order(Order::PressTalk { release_follows: true });
    user.view_until(|view| view.microphone == cg_core::assistant::Microphone::On).await;
    user.view_until(|view| view.sharing == SharingState::On).await;
}

fn is_heard_saying(user: &User, text: &str) {
    user.voice.send(VoiceEvent::Speech(VadEvent::Preview(user.voice.sound(text))));
}

fn falls_silent(user: &User, sound: &[f32]) {
    user.voice.send(VoiceEvent::Speech(VadEvent::EndpointCandidate(sound.to_vec())));
}

fn instructions(user: &User) -> Vec<String> {
    user.world.model.contexts.lock().unwrap().iter().map(|context| context.user_instruction.clone()).collect()
}

async fn a_while() {
    tokio::time::sleep(ms(100)).await;
}

#[tokio::test(start_paused = true)]
async fn an_application_opens_during_the_sentence() {
    let mut user = user(witness());
    user.starts_listening().await;
    user.view_until(|view| view.sharing == SharingState::On).await;
    user.voice.starts_speaking();
    is_heard_saying(&user, "Open Firefox and");
    a_while().await;
    assert!(user.world.desktop.opened().is_empty());
    is_heard_saying(&user, OPENING);
    until(|| user.world.desktop.opened() == ["Firefox"]).await;
    assert!(user.view().activity.is_empty(), "it is not an instruction yet");
    user.voice.finishes(user.voice.sound("Open Firefox and search for cats"));
    user.signal(|signal| *signal == Signal::Cue(Cue::Done)).await;
    assert_eq!((user.world.desktop.opened().len(), user.world.desktop.typed()), (1, "Firefox".into()));
    assert_eq!(instructions(&user), ["Open Firefox and search for cats"]);
}

#[tokio::test(start_paused = true)]
async fn an_application_opens_at_a_pause_of_a_hold() {
    let mut user = user(witness());
    holds_the_key(&user).await;
    user.says(OPENING);
    until(|| user.world.desktop.opened() == ["Firefox"]).await;
    user.voice.is_saying("cats");
    user.order(RELEASE);
    user.signal(|signal| *signal == Signal::Cue(Cue::Done)).await;
    assert_eq!((user.world.desktop.opened().len(), user.world.desktop.typed()), (1, "Firefox".into()));
    assert_eq!(instructions(&user), ["Open Firefox and search for cats"]);
}

#[tokio::test(start_paused = true)]
async fn the_final_text_can_ask_for_the_window_from_before() {
    let mut user = user(witness());
    holds_the_key(&user).await;
    user.says(OPENING);
    until(|| user.world.desktop.opened().len() == 1).await;
    user.voice.is_saying("this");
    user.order(RELEASE);
    user.signal(|signal| *signal == Signal::Cue(Cue::Done)).await;
    assert_eq!((user.world.desktop.went_back(), user.world.desktop.typed()), (vec!["KWrite".into()], "KWrite".into()));
}

#[tokio::test(start_paused = true)]
async fn whatever_ends_the_sentence_otherwise_brings_the_window_back() {
    type End = fn(&User);
    let ends: [(&str, End); 8] = [
        ("the stop button, or Escape", |user| user.order(Order::Stop)),
        ("the microphone", |user| user.voice.send(VoiceEvent::Lost)),
        ("the end of sharing", |user| user.desktop.happens(cg_core::ports::SharingEvent::Ended)),
        ("a typed instruction", |user| user.order(Order::Submit("Hello".into()))),
        ("“stop listening”", |user| user.voice.finishes(user.voice.sound("Stop listening"))),
        ("“cancel”", |user| user.voice.finishes(user.voice.sound("Cancel"))),
        ("a cough", |user| user.voice.finishes(user.voice.sound("..."))),
        ("words that nobody could hear", |user| {
            user.voice.fail("Too quiet");
            user.voice.finishes(user.voice.sound("cats"));
        }),
    ];
    for (what, end) in ends {
        let user = user(witness());
        user.starts_listening().await;
        user.view_until(|view| view.sharing == SharingState::On).await;
        user.voice.starts_speaking();
        is_heard_saying(&user, OPENING);
        until(|| user.world.desktop.opened().len() == 1).await;
        end(&user);
        until(|| user.world.desktop.went_back() == ["KWrite"]).await;
        // Longer than a typed instruction takes to begin.
        tokio::time::sleep(ms(250)).await;
        assert_eq!(user.world.model.calls(), usize::from(what == "a typed instruction"), "{what}");
    }
}

#[tokio::test(start_paused = true)]
async fn sharing_ends_only_after_the_window_is_back() {
    let user = user(witness());
    holds_the_key(&user).await;
    user.says(OPENING);
    until(|| user.world.desktop.opened().len() == 1).await;
    let desktop = user.world.desktop.clone();
    user.desktop.on_stop(move || desktop.went_back().len());
    user.order(Order::Stop);
    until(|| user.desktop.stops() == 1).await;
    assert_eq!(user.desktop.seen_at_stop(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_hold_with_a_part_that_nobody_could_hear_undoes_it() {
    let user = user(witness());
    holds_the_key(&user).await;
    user.says(OPENING);
    until(|| user.world.desktop.opened().len() == 1).await;
    user.voice.fail("Too quiet");
    user.says("cats, no, Notes");
    user.order(RELEASE);
    until(|| user.world.desktop.went_back().len() == 1).await;
    a_while().await;
    assert_eq!(user.world.model.calls(), 0);
}

#[tokio::test(start_paused = true)]
async fn the_model_answers_while_the_key_is_still_held() {
    let mut user = user(witness());
    holds_the_key(&user).await;
    user.says("Summarise the page");
    until(|| *user.world.model.completed.lock().unwrap() == 1).await;
    a_while().await;
    let view = user.view();
    assert_eq!((view.state.label().as_str(), view.activity.len()), ("Summarise the page", 0), "nobody sees the answer yet");
    assert!(user.world.desktop.kinds().is_empty());
    user.order(RELEASE);
    user.signal(|signal| *signal == Signal::Cue(Cue::Done)).await;
    assert_eq!((user.world.model.calls(), user.world.desktop.typed()), (1, "KWrite".into()));
}

#[tokio::test(start_paused = true)]
async fn the_model_is_asked_again_when_more_is_said_in_a_hold() {
    let mut user = user(witness());
    holds_the_key(&user).await;
    user.says("Summarise the page");
    until(|| user.world.model.calls() == 1).await;
    user.voice.is_saying("in Spanish");
    user.order(RELEASE);
    user.signal(|signal| *signal == Signal::Cue(Cue::Done)).await;
    assert_eq!(instructions(&user), ["Summarise the page", "Summarise the page in Spanish"]);
    assert_eq!(user.world.desktop.typed(), "KWrite");
}

#[tokio::test(start_paused = true)]
async fn a_short_silence_asks_the_model_and_speech_takes_that_back() {
    for goes_on in [false, true] {
        let mut user = user(witness());
        user.starts_listening().await;
        user.view_until(|view| view.sharing == SharingState::On).await;
        user.voice.starts_speaking();
        let mut sound = user.voice.sound("Summarise the page");
        falls_silent(&user, &sound);
        until(|| *user.world.model.completed.lock().unwrap() == 1).await;
        assert!(user.world.desktop.kinds().is_empty());
        if goes_on {
            user.voice.send(VoiceEvent::Speech(VadEvent::EndpointCandidateRevoked));
            sound = user.voice.sound("Summarise the page in Spanish");
        }
        user.voice.finishes(sound);
        user.signal(|signal| *signal == Signal::Cue(Cue::Done)).await;
        assert_eq!((user.world.model.calls(), user.world.desktop.typed()), (1 + usize::from(goes_on), "KWrite".into()));
    }
}

#[tokio::test(start_paused = true)]
async fn the_model_does_not_hear_of_what_is_said_to_skyplane() {
    for said in ["Stop listening", "Cancel", "Share my screen", "..."] {
        let user = user(witness());
        holds_the_key(&user).await;
        user.says(said);
        until(|| user.voice.transcriptions() == 1).await;
        a_while().await;
        assert_eq!(user.world.model.calls(), 0, "{said}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_speech_service_that_charges_for_each_text_gets_none_more() {
    let user = user(witness());
    user.voice.take_only_finished();
    user.starts_listening().await;
    user.view_until(|view| view.sharing == SharingState::On).await;
    user.voice.starts_speaking();
    is_heard_saying(&user, OPENING);
    let sound = user.voice.sound("Summarise the page");
    falls_silent(&user, &sound);
    a_while().await;
    assert_eq!((user.world.model.calls(), user.world.desktop.opened().len()), (0, 0));
    user.voice.finishes(sound);
    until(|| user.world.desktop.typed() == "KWrite").await;
    assert_eq!((user.voice.transcriptions(), user.world.model.calls()), (1, 1));
}

#[tokio::test(start_paused = true)]
async fn an_answer_to_a_question_starts_nothing() {
    let user = user(
        world(Model::script(vec![done(vec![press("q", &[Modifier::MAIN_NAME])])]))
            .with_apps()
            .config(|config| config.max_questions_ahead = 2),
    );
    user.order(Order::Submit("Quit".into()));
    user.view_until(|view| view.confirmation.is_some()).await;
    holds_the_key(&user).await;
    user.says("Yes, summarise the page");
    until(|| user.voice.transcriptions() == 1).await;
    user.says("open Firefox and search for");
    until(|| user.voice.transcriptions() == 2).await;
    a_while().await;
    assert_eq!((user.world.model.calls(), user.world.desktop.kinds().len()), (1, 0));
    assert!(user.view().confirmation.is_some());
}

#[tokio::test(start_paused = true)]
async fn nothing_starts_without_the_users_consent_to_share() {
    let user = careful_user(witness());
    user.starts_listening().await;
    user.voice.starts_speaking();
    is_heard_saying(&user, OPENING);
    user.view_until(|view| view.state.label() == OPENING).await;
    falls_silent(&user, &user.voice.sound("Summarise the page"));
    until(|| user.voice.transcriptions() == 2).await;
    a_while().await;
    assert_eq!((user.world.model.calls(), user.world.desktop.kinds().len()), (0, 0));
    assert_eq!(user.view().sharing, SharingState::Off);
    user.order(Order::Stop);
    user.view_until(|view| view.state == AssistantState::Idle).await;
}
