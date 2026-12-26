//! Sentences and turns that end too early.

use crate::support::*;
use crate::world::*;
use cg_core::assistant::{Microphone, Order, SharingState, Signal};
use cg_core::engine::CONTINUE;
use cg_core::key_chord::Modifier;
use cg_core::models::{AssistantState, DesktopActionKind as Kind};
use cg_core::ports::{SharingEvent, VoiceEvent};
use cg_core::vad::VadEvent;
use std::time::Duration;

fn asked(user: &User) -> Vec<String> {
    user.world.model.contexts.lock().unwrap().iter().map(|context| context.user_instruction.clone()).collect()
}

fn answering() -> Setup {
    world(Model::script(vec![done(vec![])]))
}

/// Waits for so long that it has to be interrupted, and is done when it goes on.
fn endless() -> Setup {
    world(Model::answering(|context| {
        Ok(if context.user_instruction == CONTINUE { done(vec![]) } else { check(vec![wait(5_000)]) })
    }))
}

async fn hears(user: &User, words: &str) {
    user.view_until(|view| view.state == AssistantState::Listening { partial_transcript: words.into() }).await;
}

#[tokio::test(start_paused = true)]
async fn a_sentence_that_breaks_off_goes_on_after_the_pause() {
    let user = user(answering());
    user.starts_listening().await;
    user.says("Write an email to...");
    hears(&user, "Write an email to").await;
    user.says("Sam and");
    hears(&user, "Write an email to Sam and").await;
    // A cough changes nothing, and neither does it matter how long the next part takes to say.
    user.says("...");
    user.voice.starts_speaking();
    tokio::time::sleep(Duration::from_secs(20)).await;
    assert!(asked(&user).is_empty());
    user.voice.finishes(user.voice.sound("Robin about the party"));
    until(|| user.world.model.calls() == 1).await;
    assert_eq!(asked(&user), ["Write an email to Sam and Robin about the party"]);
}

#[tokio::test(start_paused = true)]
async fn silence_or_a_tap_sends_the_beginning_as_it_is() {
    for tapped in [false, true] {
        let user = user(answering());
        user.starts_listening().await;
        user.says("Choose option A");
        hears(&user, "Choose option A").await;
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert_eq!(user.world.model.calls(), 0);
        if tapped {
            user.order(Order::PressTalk { release_follows: true });
            user.order(Order::ReleaseTalk { held: ms(100) });
            tokio::time::sleep(ms(300)).await;
        } else {
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        assert_eq!(asked(&user), ["Choose option A"], "tapped: {tapped}");
        assert_eq!(user.view().microphone, Microphone::On);
    }
}

/// The end of the sentence is said, but there is no text of it yet when the user sends it off.
#[tokio::test(start_paused = true)]
async fn sending_it_off_waits_for_the_text_of_the_rest() {
    for (by_key, text_comes_first) in [(false, false), (true, false), (true, true)] {
        let user = user(answering());
        user.starts_listening().await;
        user.says("Write an email to");
        hears(&user, "Write an email to").await;
        user.voice.hold();
        user.says("Sam");
        until(|| user.voice.transcriptions() == 2).await;
        if by_key {
            user.order(Order::PressTalk { release_follows: true });
            tokio::time::sleep(ms(50)).await;
            if text_comes_first {
                user.voice.release();
                tokio::time::sleep(ms(50)).await;
            }
            user.order(Order::ReleaseTalk { held: ms(100) });
        } else {
            user.order(Order::ToggleVoice);
        }
        tokio::time::sleep(ms(50)).await;
        user.voice.release();
        until(|| user.world.model.calls() == 1).await;
        assert_eq!(asked(&user), ["Write an email to Sam"], "by key: {by_key}, text comes first: {text_comes_first}");
    }
}

/// They speak on faster than the texts are made.
#[tokio::test(start_paused = true)]
async fn no_part_of_the_sentence_is_left_out() {
    let user = user(answering());
    user.starts_listening().await;
    user.says("Write an email to");
    hears(&user, "Write an email to").await;
    user.voice.hold();
    user.says("Sam and");
    until(|| user.voice.transcriptions() == 2).await;
    user.says("Robin");
    until(|| user.voice.transcriptions() == 3).await;
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert!(asked(&user).is_empty());
    user.voice.release();
    until(|| user.world.model.calls() == 1).await;
    assert_eq!(asked(&user), ["Write an email to Sam and Robin"]);
}

#[tokio::test(start_paused = true)]
async fn what_follows_a_cancel_is_an_instruction_of_its_own() {
    let user = user(answering());
    user.starts_listening().await;
    user.says("Write an email to");
    hears(&user, "Write an email to").await;
    user.voice.hold();
    user.says("Cancel");
    until(|| user.voice.transcriptions() == 2).await;
    user.says("Open Notes");
    until(|| user.voice.transcriptions() == 3).await;
    user.voice.release();
    until(|| user.world.model.calls() == 1).await;
    assert_eq!(asked(&user), ["Open Notes"]);
}

#[tokio::test(start_paused = true)]
async fn a_beginning_can_be_taken_back_right_before_a_tap() {
    let user = user(answering());
    user.starts_listening().await;
    user.says("Write an email to");
    hears(&user, "Write an email to").await;
    user.voice.hold();
    user.says("Cancel");
    until(|| user.voice.transcriptions() == 2).await;
    user.order(Order::PressTalk { release_follows: true });
    tokio::time::sleep(ms(50)).await;
    user.voice.release();
    tokio::time::sleep(ms(50)).await;
    user.order(Order::ReleaseTalk { held: ms(100) });
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert_eq!(user.world.model.calls(), 0);
}

#[tokio::test(start_paused = true)]
async fn a_beginning_can_be_taken_back() {
    let user = user(answering());
    user.starts_listening().await;
    user.says("Write an email to");
    hears(&user, "Write an email to").await;
    user.says("Cancel");
    hears(&user, "").await;
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert_eq!(user.world.model.calls(), 0);
}

#[tokio::test(start_paused = true)]
async fn words_are_not_lost_with_the_microphone_or_the_speech_service() {
    for fails in [false, true] {
        let mut user = user(answering());
        user.starts_listening().await;
        user.says("Write an email to");
        hears(&user, "Write an email to").await;
        if fails {
            user.voice.fail("No network.");
            user.says("Sam");
        } else {
            user.voice.send(VoiceEvent::Lost);
        }
        user.signal(|signal| *signal == Signal::Draft("Write an email to".into())).await;
        assert_eq!(user.world.model.calls(), 0);
    }
}

#[tokio::test(start_paused = true)]
async fn words_that_were_only_previewed_are_not_lost_either() {
    let mut user = user(answering());
    user.starts_listening().await;
    user.voice.starts_speaking();
    user.voice.send(VoiceEvent::Speech(VadEvent::Preview(user.voice.sound("Open the"))));
    hears(&user, "Open the").await;
    user.voice.fail("No network.");
    user.voice.finishes(user.voice.sound("Open the draft"));
    user.signal(|signal| *signal == Signal::Draft("Open the".into())).await;
}

/// Otherwise a "do it" after it would allow what they were about to change.
#[tokio::test(start_paused = true)]
async fn a_sentence_that_breaks_off_still_takes_back_a_question() {
    let user = user(world(Model::answering(|context| {
        Ok(done(if context.user_instruction == "Quit" { vec![press("q", &[Modifier::MAIN_NAME])] } else { vec![] }))
    })));
    user.starts_listening().await;
    user.says("Quit");
    user.view_until(|view| view.confirmation.is_some()).await;
    user.says("Change the subject to");
    until(|| asked(&user).len() == 2).await;
    user.view_until(|view| view.confirmation.is_none()).await;
    assert!(user.world.desktop.kinds().is_empty());
}

#[tokio::test(start_paused = true)]
async fn taking_over_offers_to_go_on() {
    let user = user(endless());
    user.order(Order::Submit("Wait for the export".into()));
    until(|| user.world.desktop.count(Kind::Wait) == 1).await;
    assert_eq!(user.view().unfinished, None);
    user.desktop.happens(SharingEvent::UserTookOver);
    let view = user.view_until(|view| view.offers_to_continue).await;
    assert!(view.notice.unwrap().contains("Say \"continue\""));
    assert_eq!(view.unfinished.as_deref(), Some("Wait for the export"));

    user.order(Order::Continue);
    until(|| asked(&user).last().is_some_and(|asked| asked == CONTINUE)).await;
    let view = user.view_until(|view| view.state == AssistantState::Idle).await;
    assert_eq!((view.notice, view.offers_to_continue, view.unfinished), (None, false, None));
}

#[tokio::test(start_paused = true)]
async fn a_noise_that_stops_a_turn_offers_to_go_on() {
    let user = user(endless());
    user.starts_listening().await;
    user.says("Wait for the export");
    until(|| user.world.desktop.count(Kind::Wait) == 1).await;
    user.says("...");
    let view = user.view_until(|view| view.offers_to_continue && view.unfinished.is_some()).await;
    assert_eq!(view.microphone, Microphone::On);
    user.says("Continue");
    until(|| asked(&user).last().is_some_and(|asked| asked == CONTINUE)).await;
    user.view_until(|view| view.unfinished.is_none() && view.notice.is_none()).await;
}

#[tokio::test(start_paused = true)]
async fn stopping_does_not_nag_but_the_work_is_still_there() {
    let user = user(endless());
    user.order(Order::Submit("Wait for the export".into()));
    until(|| user.world.desktop.count(Kind::Wait) == 1).await;
    user.order(Order::Stop);
    let view = user.view_until(|view| view.unfinished.is_some()).await;
    assert_eq!((view.notice, view.offers_to_continue), (None, false));
}

#[tokio::test(start_paused = true)]
async fn a_change_of_mind_counts_also_after_a_pause() {
    let user = user(answering());
    user.starts_listening().await;
    user.says("Um, write an email to Sam, no wait");
    hears(&user, "Write an email to Sam, no wait").await;
    // Neither a pause nor an "um" ends it.
    user.says("Um.");
    until(|| user.voice.transcriptions() == 2).await;
    assert!(asked(&user).is_empty());
    user.says("to Alex, uh, about the party");
    until(|| user.world.model.calls() == 1).await;
    assert_eq!(asked(&user), ["Write an email to Alex, about the party"]);
}

/// Neither taking back a "no" nor a hesitation is enough to approve something.
#[tokio::test(start_paused = true)]
async fn an_answer_is_judged_by_every_word() {
    let model = Model::script(vec![done(vec![press("q", &[Modifier::MAIN_NAME])])]);
    let user = user(world(model));
    user.starts_listening().await;
    user.says("Quit");
    user.view_until(|view| view.confirmation.is_some()).await;
    user.says("Hmm");
    user.view_until(|view| view.confirmation.as_ref().is_some_and(|asked| asked.question.starts_with("Not clear"))).await;
    user.says("No, I mean yes");
    user.view_until(|view| view.confirmation.is_none()).await;
    user.view_until(|view| matches!(view.state, AssistantState::Listening { .. })).await;
    assert!(user.world.desktop.kinds().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_hesitant_yes_approves_nothing() {
    for answer in ["Uh, yes", "Hmm, okay"] {
        let model = Model::answering(|context| {
            Ok(done(if context.user_instruction == "Quit" { vec![press("q", &[Modifier::MAIN_NAME])] } else { vec![] }))
        });
        let user = user(world(model));
        user.starts_listening().await;
        user.says("Quit");
        user.view_until(|view| view.confirmation.is_some()).await;
        user.says(answer);
        until(|| user.world.model.calls() == 2).await;
        user.view_until(|view| matches!(view.state, AssistantState::Listening { .. })).await;
        assert!(user.world.desktop.kinds().is_empty(), "{answer}");
    }
}

#[tokio::test(start_paused = true)]
async fn half_a_sentence_is_given_up_with_the_screen() {
    let user = user(answering());
    user.starts_listening().await;
    user.view_until(|view| view.sharing == SharingState::On).await;
    user.says("Write an email to...");
    hears(&user, "Write an email to").await;
    user.order(Order::RememberSharing(false));
    user.view_until(|view| view.sharing == SharingState::Off).await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!((user.view().request, user.world.model.calls()), (None, 0));
}
