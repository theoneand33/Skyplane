//! How the user hears about what is watched, and how they end it.
//! What the engine does for it is in `tests/engine/watch.rs`.

use crate::support::*;
use crate::world::*;
use cg_core::assistant::{ActivityKind, Cue, Microphone, Order, SharingState, Signal, View};
use cg_core::key_chord::Modifier;
use cg_core::models::{AssistantState, DesktopAction, DesktopActionKind as Kind};
use cg_core::ports::SharingEvent;

/// It has happened once the window says "complete".
fn scene() -> Setup {
    let model = Model::answering(|context| {
        let is_complete = context.frame.ax_summary.contains("complete");
        let watch = DesktopAction { text: Some("the download has finished".into()), ..DesktopAction::new(Kind::Watch) };
        Ok(match (context.task_id, context.user_instruction.as_str()) {
            (0, _) if is_complete => say("ubuntu.iso is there.", done(vec![])),
            (0, _) => check(vec![wait(5)]),
            (_, "Tell me when this download finishes") => done(vec![watch]),
            (_, "Quit") => done(vec![press("q", &[Modifier::MAIN_NAME])]),
            (_, "Wait") => check(vec![wait(5_000)]),
            _ => say("Something else.", done(vec![])),
        })
    });
    world(model).config(|config| {
        config.watch.poll = ms(3);
        config.watch.min_pause = ms(6);
    })
}

async fn watches(user: &User) -> View {
    user.order(Order::Submit("Tell me when this download finishes".into()));
    user.view_until(|view| !view.watches.is_empty() && view.unfinished.is_none()).await
}

fn completes(user: &User) {
    user.world.screen.change(|now| now.ax_summary = "Download complete".into());
}

fn says(view: &View, notice: &str) -> bool {
    view.notice.as_deref() == Some(notice)
}

#[tokio::test(start_paused = true)]
async fn the_bar_tells_what_is_watched_and_that_it_has_happened() {
    let mut user = user(scene());
    let view = watches(&user).await;
    assert_eq!(view.watches, ["the download has finished"]);
    assert!(says(&view, "Watching. You will be told when the download has finished."), "{:?}", view.notice);
    user.signal(|signal| *signal == Signal::Cue(Cue::Done)).await;
    completes(&user);
    let view = user.view_until(|view| view.watches.is_empty()).await;
    assert!(says(&view, "ubuntu.iso is there."));
    let last = view.activity.last().unwrap();
    assert_eq!((last.kind, last.text.as_str()), (ActivityKind::Reply, "ubuntu.iso is there."));
    assert_eq!(view.sharing, SharingState::On, "as after any other instruction");
    user.signal(|signal| *signal == Signal::Cue(Cue::Done)).await;
}

#[tokio::test(start_paused = true)]
async fn turning_off_the_microphone_leaves_the_watch() {
    for by_voice in [false, true] {
        let user = user(scene());
        watches(&user).await;
        user.starts_listening().await;
        if by_voice {
            user.says("Stop listening");
        } else {
            user.order(Order::ToggleVoice);
        }
        let view = user.view_until(|view| view.microphone == Microphone::Off).await;
        assert_eq!((view.sharing, view.watches.len()), (SharingState::On, 1));
        completes(&user);
        // The user has turned everything else off, so nothing is shared for longer than that.
        let view = user.view_until(|view| view.sharing == SharingState::Off).await;
        assert!(says(&view, "ubuntu.iso is there."), "{:?}", view.notice);
    }
}

#[tokio::test(start_paused = true)]
async fn words_end_a_watch_and_nothing_else() {
    let mut user = user(scene());
    user.order(Order::Submit("stop watching".into()));
    user.signal(|signal| *signal == Signal::Say("Something else.".into())).await;
    watches(&user).await;
    user.order(Order::Submit("stop watching the video".into()));
    user.view_until(|view| view.activity.iter().any(|entry| entry.text == "stop watching the video")).await;
    assert_eq!(user.view().watches.len(), 1);
    user.order(Order::Submit("stop watching the download".into()));
    let view = user.view_until(|view| view.watches.is_empty()).await;
    assert!(says(&view, "Stopped watching."));
    assert_eq!(view.sharing, SharingState::On);
}

#[tokio::test(start_paused = true)]
async fn nothing_is_watched_once_the_screen_is_no_longer_shared() {
    for stops in [false, true] {
        let user = user(scene());
        watches(&user).await;
        if stops {
            user.order(Order::Stop);
        } else {
            user.desktop.happens(SharingEvent::Ended);
        }
        let view = user.view_until(|view| view.sharing == SharingState::Off && view.watches.is_empty()).await;
        assert_eq!(says(&view, "Sharing stopped, so nothing is watched any more."), !stops);
        completes(&user);
        tokio::time::sleep(ms(60)).await;
        assert_eq!(user.world.desktop.count(Kind::SystemNotify), 0);
    }
}

#[tokio::test(start_paused = true)]
async fn the_screen_is_not_shared_for_longer_than_the_last_watch() {
    for does_more in [false, true] {
        let mut user = user(scene());
        watches(&user).await;
        user.starts_listening().await;
        user.order(Order::ToggleVoice);
        user.view_until(|view| view.microphone == Microphone::Off).await;
        if does_more {
            user.order(Order::Submit("Open Firefox".into()));
            user.signal(|signal| *signal == Signal::Say("Something else.".into())).await;
        }
        user.order(Order::Submit("stop watching".into()));
        let view = user.view_until(|view| view.watches.is_empty() && view.sharing == SharingState::Off).await;
        assert!(does_more || says(&view, "Stopped watching."), "{:?}", view.notice);
    }
}

#[tokio::test(start_paused = true)]
async fn ending_a_watch_leaves_what_runs_alone() {
    let mut user = user(scene().thinking(ms(200)));
    watches(&user).await;
    user.view_until(|view| view.state == AssistantState::Idle).await;
    user.order(Order::Submit("Open Firefox".into()));
    user.view_until(|view| view.state != AssistantState::Idle).await;
    user.order(Order::Submit("stop watching".into()));
    let view = user.view_until(|view| view.watches.is_empty()).await;
    assert!(says(&view, "Stopped watching.") && view.state != AssistantState::Idle);
    user.signal(|signal| *signal == Signal::Say("Something else.".into())).await;
}

#[tokio::test(start_paused = true)]
async fn without_a_model_nothing_is_watched_and_the_user_hears_that() {
    let user = user(scene());
    watches(&user).await;
    user.order(Order::UseProvider(None));
    let view = user.view_until(|view| view.watches.is_empty()).await;
    assert!(says(&view, "Nothing is watched any more."), "{:?}", view.notice);
}

#[tokio::test(start_paused = true)]
async fn ending_a_watch_does_not_answer_a_question() {
    for by_voice in [false, true] {
        let user = user(scene());
        watches(&user).await;
        if by_voice {
            user.starts_listening().await;
        }
        user.order(Order::Submit("Quit".into()));
        user.view_until(|view| view.confirmation.is_some()).await;
        if by_voice {
            user.says("Stop watching the download");
        } else {
            user.order(Order::Submit("Stop watching the download".into()));
        }
        let view = user.view_until(|view| view.watches.is_empty()).await;
        assert!(view.confirmation.is_some(), "by voice: {by_voice}");
    }
}

#[tokio::test(start_paused = true)]
async fn work_that_stopped_for_the_words_can_go_on() {
    let user = user(scene());
    watches(&user).await;
    user.starts_listening().await;
    user.order(Order::Submit("Wait".into()));
    until(|| user.world.desktop.count(Kind::Wait) == 1).await;
    user.says("Stop watching");
    let view = user.view_until(|view| view.watches.is_empty() && view.offers_to_continue).await;
    assert!(says(&view, "Stopped watching."), "{:?}", view.notice);
}
