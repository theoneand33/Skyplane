//! Sharing the screen only when the user wants it.

use crate::support::*;
use crate::world::*;
use cg_core::assistant::{Order, Page, SharingState, Signal};
use cg_core::models::AssistantState;
use cg_core::ports::SharingEvent;
use std::time::Duration;

fn answer() -> Setup {
    world(Model::script(vec![say("Done.", done(vec![]))]))
}

fn said_done(signal: &Signal) -> bool {
    *signal == Signal::Say("Done.".into())
}

#[tokio::test(start_paused = true)]
async fn an_instruction_waits_until_the_screen_is_shared() {
    let mut user = careful_user(answer());
    user.order(Order::Submit("Summarise this".into()));
    let view = user.view_until(|view| view.request.is_some()).await;
    assert_eq!(view.notice.as_deref(), Some("Click to review screen sharing."));
    assert_eq!(view.sharing, SharingState::Off);
    user.signal(|signal| *signal == Signal::Draft("Summarise this".into())).await;
    assert_eq!((user.world.model.calls(), user.desktop.log().len()), (0, 0));
    user.order(Order::ShareScreen(None));
    user.signal(|signal| *signal == Signal::Sent("Summarise this".into())).await;
    user.signal(said_done).await;
    assert_eq!(user.world.model.contexts.lock().unwrap()[0].user_instruction, "Summarise this");
    assert!(!user.view().remembers_sharing);
}

#[tokio::test(start_paused = true)]
async fn going_on_waits_for_the_screen_without_filling_the_text_field() {
    let mut user = careful_user(world(Model::answering(|_| Err(cg_core::ports::ProviderError::Other("no route".into())))));
    user.order(Order::ShareScreen(Some("Summarise this".into())));
    user.view_until(|view| view.offers_to_retry && view.unfinished.is_some()).await;
    user.order(Order::StopSharing);
    user.view_until(|view| view.sharing == SharingState::Off).await;
    let drafts = |user: &mut User| user.signals().iter().filter(|signal| matches!(signal, Signal::Draft(_))).count();
    let before = drafts(&mut user);
    user.order(Order::Continue);
    user.view_until(|view| view.request.is_some()).await;
    assert_eq!(drafts(&mut user), before);
    user.order(Order::ShareScreen(None));
    until(|| user.world.model.calls() == 2).await;
    assert_eq!(user.world.model.contexts.lock().unwrap()[1].user_instruction, "Continue");
}

#[tokio::test(start_paused = true)]
async fn sharing_takes_more_than_a_yes() {
    let mut user = careful_user(answer());
    user.starts_listening().await;
    user.says("Summarise this");
    user.view_until(|view| view.request.is_some()).await;
    user.says("Yes");
    until(|| user.voice.transcriptions() == 2).await;
    user.view_until(|view| matches!(view.state, AssistantState::Listening { .. })).await;
    assert!(user.view().request.is_some() && user.desktop.log().is_empty());
    user.says("Hey Skyplane, share my screen please");
    user.signal(said_done).await;
}

#[tokio::test(start_paused = true)]
async fn cancelling_drops_the_waiting_instruction() {
    let user = careful_user(answer());
    user.starts_listening().await;
    user.says("Summarise this");
    user.view_until(|view| view.request.is_some()).await;
    user.says("Never mind, cancel");
    user.says("Cancel");
    let view = user.view_until(|view| view.request.is_none() && view.notice.is_some()).await;
    assert_eq!(view.notice.unwrap(), "Canceled. Still listening.");
}

#[tokio::test(start_paused = true)]
async fn a_waiting_instruction_is_dropped_after_a_while_unless_the_composer_is_open() {
    let user = careful_user(answer());
    for is_open in [false, true] {
        user.order(Order::Submit("Summarise this".into()));
        user.view_until(|view| view.request.is_some()).await;
        if is_open {
            user.order(Order::Open(Page::Composer));
        }
        tokio::time::sleep(Duration::from_secs(16)).await;
        assert_eq!(user.view().request.is_some(), is_open);
    }
    user.order(Order::Close);
    user.view_until(|view| view.request.is_none()).await;
}

#[tokio::test(start_paused = true)]
async fn a_refusal_is_shown_for_a_while() {
    let mut user = user(answer());
    user.desktop.refuse_once("Not allowed.");
    user.order(Order::Submit("Summarise this".into()));
    user.signal(|signal| *signal == Signal::Draft("Summarise this".into())).await;
    let view = user.view_until(|view| view.notice.is_some()).await;
    assert_eq!((view.notice.as_deref(), view.sharing), (Some("Not allowed."), SharingState::Off));
    assert_eq!((view.state, user.world.model.calls()), (AssistantState::Idle, 0));
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert_eq!(user.view().notice, None);
}

#[tokio::test(start_paused = true)]
async fn sharing_that_ends_outside_skyplane_is_noticed() {
    let mut user = user(world(Model::script(vec![check(vec![wait(5_000)])])));
    user.order(Order::Submit("Wait".into()));
    until(|| user.world.model.calls() == 1).await;
    user.desktop.happens(SharingEvent::Ended);
    user.signal(|signal| *signal == Signal::Clear).await;
    let view = user.view_until(|view| view.sharing == SharingState::Off).await;
    assert_eq!((view.state, view.notice.as_deref()), (AssistantState::Idle, Some("Screen sharing stopped.")));
}

#[tokio::test(start_paused = true)]
async fn stop_sharing_is_remembered_and_listening_goes_on() {
    let user = user(answer());
    user.starts_listening().await;
    user.view_until(|view| view.sharing == SharingState::On).await;
    user.order(Order::StopSharing);
    let view = user.view_until(|view| view.sharing == SharingState::Off).await;
    assert!(!view.remembers_sharing);
    assert_eq!(view.notice.unwrap(), "Sharing stopped. Still listening.");
    user.order(Order::RememberSharing(true));
    user.view_until(|view| view.sharing == SharingState::On).await;
}

#[tokio::test(start_paused = true)]
async fn another_model_needs_consent_of_its_own() {
    for remembers in [false, true] {
        let mut user = if remembers { user(answer()) } else { careful_user(answer()) };
        user.order(Order::ShareScreen(Some("Summarise this".into())));
        user.signal(said_done).await;
        user.order(Order::UseProvider(Some(user.world.model.clone())));
        // Orders are carried out one after the other.
        user.order(Order::Open(Page::Memory));
        let view = user.view_until(|view| view.page.is_some()).await;
        assert_eq!(view.sharing == SharingState::On, remembers);
    }
}

#[tokio::test(start_paused = true)]
async fn only_an_accepted_keyboard_dismissal_counts() {
    let user = careful_user(answer());
    user.order(Order::Open(Page::Welcome));
    user.view_until(|v| v.page == Some(Page::Welcome)).await;
    user.voice.set_ready(false);
    user.order(Order::CloseFromKeyboard);
    user.order(Order::ToggleVoice);
    let blocked = user.view_until(|v| v.notice.is_some()).await;
    assert_eq!((blocked.page, blocked.keyboard_composer_closes), (Some(Page::Welcome), 0));
    user.voice.set_ready(true);
    for (order, count) in [(Order::Close, 0), (Order::CloseFromKeyboard, 1)] {
        user.order(Order::Open(Page::Composer));
        user.view_until(|v| v.page == Some(Page::Composer)).await;
        user.order(order);
        let closed = user.view_until(|v| v.page.is_none()).await;
        assert_eq!(closed.keyboard_composer_closes, count);
    }
}
