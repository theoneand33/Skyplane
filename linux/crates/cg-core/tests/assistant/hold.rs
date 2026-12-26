//! The talk key: a tap, a hold, and desktops that say nothing about the release.

use crate::support::*;
use crate::world::*;
use cg_core::assistant::{Cue, Microphone, Order, Page, SharingState, Signal, View};
use cg_core::engine::EngineConfig;
use cg_core::key_chord::Modifier;
use cg_core::models::{AssistantState, DesktopActionKind as Kind};
use cg_core::ports::VoiceEvent;
use cg_core::vad::VadEvent;
use std::time::Duration;

const PRESS: Order = Order::PressTalk { release_follows: true };
const PRESS_ONLY: Order = Order::PressTalk { release_follows: false };
/// After a hold, and after a tap.
const RELEASE: Order = Order::ReleaseTalk { held: Duration::from_secs(1) };
const TAPPED: Order = Order::ReleaseTalk { held: Duration::from_millis(100) };

fn answer() -> Setup {
    world(Model::script(vec![done(vec![]), done(vec![])]))
}

fn is_listening(view: &View) -> bool {
    view.microphone == Microphone::On && matches!(view.state, AssistantState::Listening { .. })
}

async fn presses(user: &User) {
    user.order(PRESS);
    user.view_until(|view| view.microphone == Microphone::On).await;
}

/// The words after a pause, once what was said before it is known.
async fn says_and_pauses(user: &User, text: &str) {
    let before = user.voice.transcriptions();
    user.says(text);
    until(|| user.voice.transcriptions() == before + 1).await;
}

fn instructions(user: &User) -> Vec<String> {
    user.world.model.contexts.lock().unwrap().iter().map(|context| context.user_instruction.clone()).collect()
}

#[tokio::test(start_paused = true)]
async fn a_hold_is_one_instruction_and_closes_the_microphone() {
    let mut user = user(answer());
    presses(&user).await;
    says_and_pauses(&user, "Open the browser").await;
    user.view_until(|view| view.state.label() == "Open the browser").await;
    says_and_pauses(&user, "...").await;
    user.voice.is_saying("and go to the news");
    assert_eq!(user.world.model.calls(), 0, "nothing is sent before the release");
    user.order(RELEASE);
    user.signal(|signal| *signal == Signal::Cue(Cue::Done)).await;
    assert_eq!(instructions(&user), ["Open the browser and go to the news"]);
    let view = user.view();
    assert_eq!((view.state, view.microphone, view.sharing), (AssistantState::Idle, Microphone::Off, SharingState::On));
    assert!(!user.voice.is_listening());
}

#[tokio::test(start_paused = true)]
async fn the_release_waits_for_every_text() {
    let mut user = user(answer());
    presses(&user).await;
    user.voice.hold();
    says_and_pauses(&user, "Open the browser").await;
    user.voice.is_saying("and go to the news");
    user.order(RELEASE);
    let view = user.view_until(|view| view.microphone == Microphone::Off && view.state.label() == "Transcribing").await;
    assert_eq!((view.sharing, user.voice.cancelled()), (SharingState::On, 0));
    until(|| user.voice.transcriptions() == 2).await;
    user.voice.release();
    user.signal(|signal| *signal == Signal::Cue(Cue::Done)).await;
    assert_eq!(instructions(&user), ["Open the browser and go to the news"]);
}

#[tokio::test(start_paused = true)]
async fn the_words_before_a_pause_stay_while_more_are_spoken() {
    let user = user(answer());
    presses(&user).await;
    says_and_pauses(&user, "Open the browser").await;
    user.view_until(|view| view.state.label() == "Open the browser").await;
    user.voice.starts_speaking();
    user.voice.send(VoiceEvent::Speech(VadEvent::Preview(user.voice.sound("and go"))));
    user.view_until(|view| view.state.label() == "Open the browser and go").await;
}

#[tokio::test(start_paused = true)]
async fn a_tap_starts_and_stops_listening() {
    let user = user(answer());
    user.order(PRESS);
    user.order(TAPPED);
    user.view_until(is_listening).await;
    user.says("Hello");
    until(|| user.world.model.calls() == 1).await;
    user.view_until(is_listening).await;
    user.order(PRESS);
    user.order(TAPPED);
    let view = user.view_until(|view| view.microphone == Microphone::Off).await;
    assert_eq!((view.state, view.sharing), (AssistantState::Idle, SharingState::Off));
}

#[tokio::test(start_paused = true)]
async fn a_tap_sends_off_what_is_being_said() {
    for has_paused in [false, true] {
        let user = user(answer());
        user.starts_listening().await;
        if has_paused {
            user.voice.starts_speaking();
            let sound = user.voice.sound("Hello");
            user.order(PRESS);
            user.voice.finishes(sound);
            until(|| user.voice.transcriptions() == 1).await;
        } else {
            user.voice.is_saying("Hello");
            user.order(PRESS);
        }
        user.order(TAPPED);
        until(|| user.world.model.calls() == 1).await;
        assert_eq!((instructions(&user), user.view().microphone), (vec!["Hello".into()], Microphone::On));
    }
}

#[tokio::test(start_paused = true)]
async fn a_hold_while_listening_is_one_instruction_too() {
    let user = user(answer());
    user.starts_listening().await;
    user.order(PRESS);
    says_and_pauses(&user, "Open the browser").await;
    user.voice.is_saying("and go to the news");
    user.order(RELEASE);
    until(|| user.world.model.calls() == 1).await;
    assert_eq!(
        (instructions(&user), user.view().microphone),
        (vec!["Open the browser and go to the news".into()], Microphone::Off)
    );
}

#[tokio::test(start_paused = true)]
async fn a_hold_without_words_closes_the_microphone() {
    for cough in [false, true] {
        let user = user(answer());
        presses(&user).await;
        if cough {
            user.says("...");
        }
        user.order(RELEASE);
        let view = user.view_until(|view| view.microphone == Microphone::Off && view.sharing == SharingState::Off).await;
        assert_eq!((view.state, view.notice, user.world.model.calls()), (AssistantState::Idle, None, 0));
    }
}

#[tokio::test(start_paused = true)]
async fn a_press_stops_the_running_task_before_the_release() {
    let user = user(world(Model::script(vec![check(vec![wait(5_000)])])));
    user.starts_listening().await;
    user.says("Wait for it");
    until(|| user.world.desktop.count(Kind::Wait) == 1).await;
    user.order(PRESS);
    until(|| *user.world.desktop.released.lock().unwrap() > 0).await;
    user.view_until(is_listening).await;
    user.order(RELEASE);
    user.view_until(|view| view.microphone == Microphone::Off).await;
}

#[tokio::test(start_paused = true)]
async fn a_press_drops_an_instruction_that_is_not_understood_yet() {
    let user = user(answer());
    user.starts_listening().await;
    user.voice.hold();
    user.says("Hello");
    until(|| user.voice.transcriptions() == 1).await;
    user.order(PRESS);
    until(|| user.voice.cancelled() == 1).await;
    user.view_until(is_listening).await;
}

#[tokio::test(start_paused = true)]
async fn a_hold_without_words_leaves_the_question_open() {
    let user = user(world(Model::script(vec![done(vec![press("q", &[Modifier::MAIN_NAME])])])));
    user.order(Order::Submit("Quit".into()));
    let asked = user.view_until(|view| view.confirmation.is_some()).await.confirmation;
    presses(&user).await;
    user.order(RELEASE);
    let view = user.view_until(|view| view.microphone == Microphone::Off).await;
    assert_eq!((view.confirmation, view.sharing), (asked, SharingState::On));
}

#[tokio::test(start_paused = true)]
async fn without_a_release_the_next_press_sends_off_the_hold() {
    let user = user(answer());
    presses(&user).await;
    says_and_pauses(&user, "Hello").await;
    user.order(PRESS_ONLY);
    until(|| user.world.model.calls() == 1).await;
    assert_eq!(user.view().microphone, Microphone::Off);
    user.order(RELEASE);
    presses(&user).await;
}

#[tokio::test(start_paused = true)]
async fn a_desktop_without_releases_works_as_with_the_button() {
    let user = user(answer());
    user.order(PRESS_ONLY);
    user.view_until(is_listening).await;
    user.says("Hello");
    until(|| user.world.model.calls() == 1).await;
    user.view_until(is_listening).await;
    user.voice.is_saying("Hello again");
    user.order(PRESS_ONLY);
    until(|| user.world.model.calls() == 2).await;
    user.view_until(is_listening).await;
    user.order(PRESS_ONLY);
    user.view_until(|view| view.microphone == Microphone::Off).await;
}

#[tokio::test(start_paused = true)]
async fn an_unexpected_release_sends_off_the_rest() {
    let user = user(answer());
    user.order(PRESS_ONLY);
    user.view_until(is_listening).await;
    user.voice.is_saying("Hello");
    user.order(RELEASE);
    until(|| user.world.model.calls() == 1).await;
    assert_eq!((instructions(&user), user.view().microphone), (vec!["Hello".into()], Microphone::Off));
}

#[tokio::test(start_paused = true)]
async fn a_new_press_makes_way_for_new_words() {
    let user = user(answer());
    presses(&user).await;
    user.voice.hold();
    user.voice.is_saying("Hello");
    user.order(RELEASE);
    until(|| user.voice.transcriptions() == 1).await;
    presses(&user).await;
    until(|| user.voice.cancelled() == 1).await;
    user.voice.release();
    user.voice.is_saying("Goodbye moon");
    user.order(RELEASE);
    until(|| user.world.model.calls() == 1).await;
    assert_eq!(instructions(&user), ["Goodbye moon"]);
}

#[tokio::test(start_paused = true)]
async fn stop_drops_a_hold() {
    let user = user(answer());
    presses(&user).await;
    says_and_pauses(&user, "Hello").await;
    user.order(Order::Stop);
    user.order(RELEASE);
    user.view_until(|view| view.microphone == Microphone::Off).await;
    tokio::time::sleep(ms(100)).await;
    assert_eq!((user.world.model.calls(), user.view().state), (0, AssistantState::Idle));
}

#[tokio::test(start_paused = true)]
async fn holds_can_answer_a_question() {
    for (answer, pressed) in [("Yes, go ahead", 1), ("No", 0)] {
        let user = user(world(Model::script(vec![done(vec![press("q", &[Modifier::MAIN_NAME])])])));
        for words in ["Quit", answer] {
            presses(&user).await;
            user.voice.is_saying(words);
            user.order(RELEASE);
            user.view_until(|view| view.microphone == Microphone::Off && view.confirmation.is_some() == (words == "Quit")).await;
        }
        user.view_until(|view| view.state == AssistantState::Idle).await;
        assert_eq!(user.world.desktop.count(Kind::PressKey), pressed, "{answer}");
    }
}

/// The compact bar has no keyboard on GNOME, and after a hold nobody listens for a "yes" either.
#[tokio::test(start_paused = true)]
async fn a_question_after_a_hold_can_be_answered_by_key() {
    let user = user(world(Model::script(vec![done(vec![press("q", &[Modifier::MAIN_NAME])])])));
    // The first asks. The others leave it open: one without words, one that is no clear answer.
    for words in ["Quit", "", "Not sure"] {
        presses(&user).await;
        assert_eq!(user.view().page, None, "{words}");
        if !words.is_empty() {
            user.voice.is_saying(words);
        }
        user.order(RELEASE);
        let view = user.view_until(|view| view.microphone == Microphone::Off && view.page.is_some()).await;
        assert_eq!((view.page, view.confirmation.is_some()), (Some(Page::Composer), true), "{words}");
    }
    let id = user.view().confirmation.unwrap().request.id;
    user.order(Order::Answer { id, approved: true });
    until(|| user.world.desktop.count(Kind::PressKey) == 1).await;
    assert_eq!(user.view().page, None);
}

#[tokio::test(start_paused = true)]
async fn a_question_while_listening_stays_on_the_bar() {
    let user = user(world(Model::script(vec![done(vec![press("q", &[Modifier::MAIN_NAME])])])));
    user.starts_listening().await;
    user.says("Quit");
    let view = user.view_until(|view| view.confirmation.is_some()).await;
    assert_eq!((view.microphone, view.page), (Microphone::On, None));
}

#[tokio::test(start_paused = true)]
async fn a_tap_drops_the_question() {
    let user = user(world(Model::script(vec![done(vec![press("q", &[Modifier::MAIN_NAME])])])));
    user.order(Order::Submit("Quit".into()));
    user.view_until(|view| view.confirmation.is_some()).await;
    user.order(PRESS);
    user.order(TAPPED);
    let view = user.view_until(is_listening).await;
    assert_eq!((view.confirmation, view.page), (None, None));
    assert_eq!(user.world.desktop.count(Kind::PressKey), 0);
}

#[tokio::test(start_paused = true)]
async fn a_hold_can_allow_the_screen_that_an_instruction_waits_for() {
    let user = careful_user(answer());
    for words in ["Summarise this", "Share my screen"] {
        presses(&user).await;
        user.voice.is_saying(words);
        user.order(RELEASE);
        user.view_until(|view| view.microphone == Microphone::Off && view.request.is_some() == (words == "Summarise this")).await;
    }
    until(|| user.world.model.calls() == 1).await;
    assert_eq!(instructions(&user), ["Summarise this"]);
}

#[tokio::test(start_paused = true)]
async fn a_hold_is_whole_when_the_screen_is_shared_meanwhile() {
    let user = careful_user(answer());
    user.order(Order::Submit("Summarise this".into()));
    user.view_until(|view| view.request.is_some()).await;
    presses(&user).await;
    says_and_pauses(&user, "Do not").await;
    user.order(Order::ShareScreen(None));
    user.view_until(|view| view.sharing == SharingState::On && view.state.label() == "Do not").await;
    user.voice.is_saying("open the browser");
    user.order(RELEASE);
    until(|| user.world.model.calls() == 1).await;
    assert_eq!((instructions(&user), user.view().request), (vec!["Do not open the browser".into()], None));
}

#[tokio::test(start_paused = true)]
async fn a_request_starts_after_a_hold_that_does_not_replace_it() {
    for words in [None, Some("..."), Some("Yes")] {
        let user = careful_user(answer());
        user.order(Order::Submit("Summarise this".into()));
        user.view_until(|view| view.request.is_some()).await;
        presses(&user).await;
        user.order(Order::ShareScreen(None));
        user.view_until(|view| view.sharing == SharingState::On).await;
        tokio::time::sleep(ms(200)).await;
        assert_eq!(user.world.model.calls(), 0, "nothing starts while the key is held");
        if let Some(words) = words {
            user.voice.is_saying(words);
        }
        user.order(RELEASE);
        until(|| user.world.model.calls() == 1).await;
        assert_eq!((instructions(&user), user.view().microphone), (vec!["Summarise this".into()], Microphone::Off));
    }
}

#[tokio::test(start_paused = true)]
async fn a_typed_instruction_replaces_the_whole_hold() {
    let user = user(answer());
    presses(&user).await;
    says_and_pauses(&user, "Do not").await;
    user.order(Order::Submit("Hello".into()));
    user.view_until(|view| view.microphone == Microphone::Off).await;
    user.order(RELEASE);
    until(|| user.world.model.calls() == 1).await;
    user.view_until(|view| view.state == AssistantState::Idle).await;
    assert_eq!(instructions(&user), ["Hello"]);
}

#[tokio::test(start_paused = true)]
async fn a_subscription_model_stops_looking_at_the_screen_with_the_release() {
    let looks_often = |config: &mut EngineConfig| {
        config.observation.poll = ms(5);
        config.observation.min_interval = ms(10);
        config.observation.speech_pause = ms(50);
    };
    let user = start(world(Model::script(vec![done(vec![])])).config(looks_often), true);
    user.order(Order::ShareScreen(None));
    user.view_until(|view| view.sharing == SharingState::On).await;
    presses(&user).await;
    until(|| user.world.model.calls() == 1).await;
    user.voice.is_saying("Hello");
    user.order(RELEASE);
    until(|| instructions(&user).contains(&"Hello".into())).await;
    let view = user.view_until(|view| view.state == AssistantState::Idle).await;
    assert_eq!(view.sharing, SharingState::On);
    let calls = user.world.model.calls();
    user.world.screen.change(|now| now.window_title = "Another document".into());
    tokio::time::sleep(ms(300)).await;
    assert_eq!(user.world.model.calls(), calls);
}

#[tokio::test(start_paused = true)]
async fn a_microphone_that_breaks_in_the_middle_of_a_word_ends_the_hold() {
    let user = user(answer());
    user.order(PRESS);
    user.view_until(is_listening).await;
    user.voice.send(VoiceEvent::Speech(VadEvent::SpeechStarted));
    user.order(RELEASE);
    let view = user.view_until(|view| view.microphone == Microphone::Off && view.state == AssistantState::Idle).await;
    assert_eq!(view.notice, None);
}

#[tokio::test(start_paused = true)]
async fn a_hold_without_words_leaves_a_request_from_the_text_field_only_for_a_while() {
    let user = careful_user(answer());
    user.order(Order::Submit("Summarise this".into()));
    user.view_until(|view| view.request.is_some()).await;
    user.order(Order::Open(Page::Composer));
    tokio::time::sleep(Duration::from_secs(20)).await;
    presses(&user).await;
    user.order(RELEASE);
    user.view_until(|view| view.microphone == Microphone::Off).await;
    assert!(user.view().request.is_some());
    tokio::time::sleep(Duration::from_secs(20)).await;
    assert_eq!((user.view().request, user.view().notice), (None, None));
}
