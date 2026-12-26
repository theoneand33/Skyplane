//! The assistant with the real turn engine, a scripted model and a user made of code.

mod ahead;
mod consent;
mod cut_off;
mod hold;
mod routines;
mod stress;
mod support;
mod vocabulary;
mod voice;
mod watching;
#[path = "../engine/support.rs"]
#[allow(dead_code)]
mod world;

use crate::support::*;
use crate::world::*;
use cg_core::assistant::{ActivityKind, Cue, Microphone, Order, Page, SharingState, Signal};
use cg_core::key_chord::Modifier;
use cg_core::models::{AssistantState, DesktopActionKind as Kind};
use cg_core::ports::SharingEvent;

#[tokio::test(start_paused = true)]
async fn a_typed_instruction_is_carried_out() {
    let mut user = user(world(Model::script(vec![say("Opened.", done(vec![click(10.0, 20.0)]))])));
    user.order(Order::Open(Page::Composer));
    user.order(Order::Submit("  Open the draft  ".into()));
    user.signal(|signal| *signal == Signal::Cue(Cue::Done)).await;
    let view = user.view();
    assert_eq!((view.state, view.page, view.sharing), (AssistantState::Idle, None, SharingState::On));
    let activity: Vec<_> = view.activity.iter().map(|entry| (entry.kind, entry.text.as_str())).collect();
    use ActivityKind::*;
    assert_eq!(activity, [(Instruction, "Open the draft"), (Reply, "Opened."), (Action, "click")]);
    let shown = user.signals();
    assert!(shown.iter().any(|signal| matches!(signal, Signal::Point { label, .. } if label == "click")));
    assert!(shown.contains(&Signal::Clicked) && shown.contains(&Signal::Say("Opened.".into())));
    assert_eq!(view.notice, None, "the reply is already on the screen");
    user.order(Order::Stop);
    user.signal(|signal| *signal == Signal::Clear).await;
}

#[tokio::test(start_paused = true)]
async fn typed_text_comes_back_when_the_turn_fails() {
    let mut user = user(world(Model::answering(|_| Err(cg_core::ports::ProviderError::Other("no route".into())))));
    user.order(Order::Submit("Open the draft".into()));
    user.signal(|signal| *signal == Signal::Draft("Open the draft".into())).await;
    let view = user.view_until(|view| view.notice.is_some()).await;
    assert_eq!(view.notice.unwrap(), "Couldn't get an answer from Test: no route. Check Settings → Agent.");
    assert_eq!((view.state, view.offers_to_retry), (AssistantState::Idle, true));
    user.order(Order::DismissNotice);
    user.view_until(|view| !view.offers_to_retry).await;
}

#[tokio::test(start_paused = true)]
async fn why_the_model_failed_is_told_without_secrets() {
    let error = "Bad key sk-abcdefghijklmnopqrstuvwx";
    let user = user(world(Model::answering(move |_| Err(cg_core::ports::ProviderError::Other(error.into())))));
    user.order(Order::Submit("Open the draft".into()));
    let view = user.view_until(|view| view.notice.is_some()).await;
    assert_eq!(view.notice.unwrap(), "Couldn't get an answer from Test: not shown. Check Settings → Agent.");
}

#[tokio::test(start_paused = true)]
async fn what_the_user_denied_is_not_offered_again() {
    let user = user(world(Model::script(vec![done(vec![press("q", &[Modifier::MAIN_NAME])])])));
    user.order(Order::Submit("Quit".into()));
    let id = user.view_until(|view| view.confirmation.is_some()).await.confirmation.unwrap().request.id;
    user.order(Order::Answer { id, approved: false });
    let view = user.view_until(|view| view.notice.is_some()).await;
    assert_eq!((view.notice.as_deref(), view.offers_to_retry), (Some("Action denied."), false));
}

#[tokio::test(start_paused = true)]
async fn a_continue_that_fails_does_not_offer_what_is_done_already() {
    let model = Model::answering(|context| match context.user_instruction.as_str() {
        "Send the report" => Ok(done(vec![])),
        _ => Err(cg_core::ports::ProviderError::Other("no route".into())),
    });
    let mut user = user(world(model));
    user.order(Order::Submit("Send the report".into()));
    user.signal(|signal| *signal == Signal::Cue(Cue::Done)).await;
    user.order(Order::Submit("Continue".into()));
    let view = user.view_until(|view| view.notice.is_some()).await;
    assert!(!view.offers_to_retry);
}

#[tokio::test(start_paused = true)]
async fn trying_again_takes_the_instruction_back_out_of_the_text_field() {
    for again in [Order::Continue, Order::Repeat] {
        let mut user = user(world(Model::answering(|_| Err(cg_core::ports::ProviderError::Other("no route".into())))));
        user.order(Order::Submit("Open the draft".into()));
        user.view_until(|view| view.offers_to_retry && view.unfinished.is_some()).await;
        assert!(user.signals().contains(&Signal::Draft("Open the draft".into())));
        // Sharing the screen for the first try may have sent one already.
        let sent = |user: &mut User| user.signals().iter().filter(|signal| matches!(signal, Signal::Sent(_))).count();
        let before = sent(&mut user);
        user.order(again);
        until(|| user.world.model.calls() == 2).await;
        assert_eq!(sent(&mut user), before + 1);
        // It fails again, and comes back as the user wrote it.
        user.view_until(|view| view.offers_to_retry).await;
        let last = user.signals().iter().rfind(|signal| matches!(signal, Signal::Draft(_)));
        assert_eq!(last, Some(&Signal::Draft("Open the draft".into())));
    }
}

#[tokio::test(start_paused = true)]
async fn a_pinned_instruction_is_no_answer_to_a_question() {
    let model = Model::answering(|context| {
        Ok(done(if context.user_instruction == "Quit" { vec![press("q", &[Modifier::MAIN_NAME])] } else { vec![] }))
    });
    let user = user(world(model));
    user.order(Order::Submit("Quit".into()));
    user.view_until(|view| view.confirmation.is_some()).await;
    user.order(Order::Run("Send the email".into()));
    until(|| user.world.model.calls() == 2).await;
    user.view_until(|view| view.state == AssistantState::Idle).await;
    assert!(user.world.desktop.kinds().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_sound_calls_the_user_when_they_are_needed() {
    let quits = Model::script(vec![done(vec![press("q", &[Modifier::MAIN_NAME])])]);
    let fails = Model::answering(|_| Err(cg_core::ports::ProviderError::Other("no route".into())));
    for model in [quits, fails] {
        let mut user = user(world(model));
        user.order(Order::Submit("Quit".into()));
        user.signal(|signal| *signal == Signal::Cue(Cue::Attention)).await;
        assert!(!user.signals().contains(&Signal::Cue(Cue::Done)));
    }
}

#[tokio::test(start_paused = true)]
async fn a_question_about_a_typed_instruction_opens_the_composer() {
    let user = user(world(Model::script(vec![done(vec![press("q", &[Modifier::MAIN_NAME])])])));
    user.order(Order::Submit("Quit".into()));
    let view = user.view_until(|view| view.confirmation.is_some()).await;
    assert_eq!(view.page, Some(Page::Composer));
    let id = view.confirmation.unwrap().request.id;
    user.order(Order::Answer { id: "another".into(), approved: true });
    user.order(Order::Submit("not sure".into()));
    let view = user.view_until(|view| view.confirmation.as_ref().is_some_and(|c| c.question.starts_with("Not clear"))).await;
    assert_eq!(view.confirmation.unwrap().request.id, id);
    assert!(user.world.desktop.kinds().is_empty());
    user.order(Order::Submit("yes".into()));
    until(|| user.world.desktop.kinds() == [Kind::PressKey]).await;
    assert_eq!(user.view().page, None);
}

#[tokio::test(start_paused = true)]
async fn a_new_instruction_replaces_the_turn_and_its_reports() {
    let model = Model::answering(|context| {
        let first = context.user_instruction == "First";
        Ok(if first { check(vec![wait(5_000)]) } else { say("Second done.", done(vec![])) })
    });
    let mut user = user(world(model));
    user.order(Order::Submit("First".into()));
    until(|| user.world.desktop.count(Kind::Wait) == 1).await;
    user.order(Order::Submit("Second".into()));
    user.signal(|signal| *signal == Signal::Cue(Cue::Done)).await;
    assert_eq!(user.signals().iter().filter(|signal| matches!(signal, Signal::Say(_))).count(), 1);
    assert_eq!(user.world.model.calls(), 2);
}

#[tokio::test(start_paused = true)]
async fn the_last_instruction_is_carried_out_again() {
    let user = user(world(Model::script(vec![done(vec![])])));
    let asked = || user.world.model.contexts.lock().unwrap().iter().map(|c| c.user_instruction.clone()).collect::<Vec<_>>();
    user.order(Order::Repeat);
    let view = user.view_until(|view| view.notice.is_some()).await;
    assert_eq!(view.notice.unwrap(), "There is nothing to repeat yet.");
    // "Continue" is not what the user wants to have again.
    for (count, order) in
        [Order::Submit("Archive the invoices".into()), Order::Continue, Order::Repeat, Order::Repeat].into_iter().enumerate()
    {
        user.order(order);
        until(|| asked().len() == count + 1).await;
        user.view_until(|view| view.state == AssistantState::Idle).await;
    }
    assert_eq!(asked(), ["Archive the invoices", "Continue", "Archive the invoices", "Archive the invoices"]);
}

#[tokio::test(start_paused = true)]
async fn moving_the_mouse_takes_over() {
    let mut user = user(world(Model::script(vec![check(vec![wait(5_000)])])));
    user.order(Order::Submit("Wait".into()));
    until(|| user.world.desktop.count(Kind::Wait) == 1).await;
    user.desktop.happens(SharingEvent::UserTookOver);
    user.signal(|signal| *signal == Signal::Clear).await;
    let view = user.view_until(|view| view.state == AssistantState::Idle).await;
    assert_eq!(view.sharing, SharingState::On, "the next instruction can start at once");
}

#[tokio::test(start_paused = true)]
async fn stopping_lets_go_of_the_keys_before_sharing_ends() {
    let mut user = user(world(Model::script(vec![check(vec![wait(5_000)])])));
    user.order(Order::Submit("Wait".into()));
    until(|| user.world.desktop.count(Kind::Wait) == 1).await;
    let released = user.world.desktop.clone();
    user.desktop.on_stop(move || *released.released.lock().unwrap());
    user.order(Order::Stop);
    user.signal(|signal| *signal == Signal::Cue(Cue::Cancelled)).await;
    let view = user.view_until(|view| view.sharing == SharingState::Off).await;
    assert_eq!((view.state, view.microphone), (AssistantState::Idle, Microphone::Off));
    until(|| user.desktop.stops() == 1).await;
    assert!(user.desktop.seen_at_stop() > 0);
    // Sharing again waits for the old session to be gone.
    user.order(Order::ShareScreen(None));
    user.view_until(|view| view.sharing == SharingState::On).await;
    assert_eq!(user.desktop.log(), ["start", "stop", "start"]);
}

#[tokio::test(start_paused = true)]
async fn closing_ends_everything() {
    let user = user(world(Model::script(vec![check(vec![wait(5_000)])])));
    user.order(Order::Submit("Wait".into()));
    until(|| user.world.desktop.count(Kind::Wait) == 1).await;
    let (desktop, world) = user.close().await;
    assert_eq!(desktop.log(), ["start", "stop"]);
    assert_eq!(world.engine.state(), AssistantState::Idle);
}

#[tokio::test(start_paused = true)]
async fn an_instruction_needs_a_connected_model() {
    let mut user = user(world(Model::script(vec![say("Hi", done(vec![]))])));
    user.order(Order::UseProvider(None));
    user.order(Order::Submit("Hello".into()));
    user.signal(|signal| *signal == Signal::Draft("Hello".into())).await;
    assert_eq!(user.view().notice.unwrap(), "Finish connecting your model first.");
    user.order(Order::UseProvider(Some(user.world.model.clone())));
    user.order(Order::Submit("Hello".into()));
    user.signal(|signal| *signal == Signal::Say("Hi".into())).await;
}

#[tokio::test(start_paused = true)]
async fn setup_closes_only_for_a_voice_that_turns_out_to_work() {
    for works in [false, true] {
        let user = user(world(Model::script(vec![done(vec![])])));
        user.order(Order::Open(Page::Welcome));
        user.voice.set_unchecked();
        if !works {
            user.voice.break_down();
        }
        user.order(Order::Close);
        user.order(Order::ToggleVoice);
        let view = user.view_until(|view| view.notice.is_some() || view.microphone == Microphone::On).await;
        assert_eq!(view.page, (!works).then_some(Page::Welcome));
    }
}

#[tokio::test(start_paused = true)]
async fn setup_stays_open_until_there_is_a_voice_model() {
    let user = user(world(Model::script(vec![done(vec![])])));
    user.order(Order::Open(Page::Welcome));
    user.voice.set_ready(false);
    user.order(Order::Close);
    user.order(Order::Open(Page::Memory));
    user.order(Order::ToggleVoice);
    let view = user.view_until(|view| view.notice.is_some()).await;
    assert_eq!((view.page, view.microphone), (Some(Page::Welcome), Microphone::Off));
    user.voice.set_ready(true);
    user.order(Order::Close);
    user.view_until(|view| view.page.is_none()).await;
}
