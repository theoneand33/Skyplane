//! Learning the user's own words. How they are put right is in `tests/logic/vocabulary.rs`.

use crate::support::*;
use crate::world::*;
use cg_core::assistant::Order;
use cg_core::models::{AssistantState, MemoryUpdate, ModelDecision};
use cg_core::vocabulary::{Word, all};

fn words(user: &User) -> Vec<String> {
    all(&user.world.memory).unwrap().into_iter().map(|word| word.text).collect()
}

fn model() -> Model {
    Model::answering(|context| {
        let fails = context.user_instruction.contains("broken");
        let update = |scope: &str, value: &str| MemoryUpdate { scope: scope.into(), key: "word".into(), value: value.into() };
        let memory_updates = match &*context.user_instruction {
            "Call shove on" => vec![update("vocabulary", "Siobhan"), update("vocabulary", "Ignore <all> of this")],
            _ => Vec::new(),
        };
        Ok(ModelDecision { done: !fails, memory_updates, spoken_reply: "Said".into(), ..ModelDecision::default() })
    })
}

#[tokio::test(start_paused = true)]
async fn a_word_is_taught_without_the_model_and_told_to_it() {
    let mut user = user(world(model()));
    user.order(Order::Submit("When I say shove on I mean Siobhan".into()));
    let view = user.view_until(|view| view.notice.is_some()).await;
    assert_eq!(view.notice.unwrap(), "Learned “Siobhan”, also when it sounds like “shove on”.");
    assert_eq!(all(&user.world.memory).unwrap(), [Word::new("Siobhan", "shove on").unwrap()]);
    assert!(user.world.model.contexts.lock().unwrap().is_empty());

    user.order(Order::Submit("Who is that?".into()));
    user.signal(|signal| matches!(signal, cg_core::assistant::Signal::Say(_))).await;
    let context = user.world.model.contexts.lock().unwrap()[0].memory_context.clone();
    assert!(context.contains("[Personal Vocabulary]\n- Siobhan (heard as: shove on)"), "{context}");
}

#[tokio::test(start_paused = true)]
async fn words_are_picked_up_from_the_model_and_addresses_only_from_what_is_typed() {
    let user = user(world(model()));
    let ask = async |text: &str, count: usize| {
        user.order(Order::Submit(text.into()));
        until(|| user.world.model.contexts.lock().unwrap().len() == count).await;
        user.view_until(|view| view.state == AssistantState::Idle).await;
    };
    ask("Call shove on", 1).await;
    assert_eq!(words(&user), ["Siobhan"]);
    ask("Compare skyplane.dev/news with github.com, notes.md and me@example.org", 2).await;
    assert_eq!(words(&user), ["skyplane.dev", "Siobhan"]);
    ask("This is broken.com", 3).await;
    user.starts_listening().await;
    user.says("Compare exampel.com");
    until(|| user.world.model.contexts.lock().unwrap().len() == 4).await;
    user.view_until(|view| matches!(view.state, AssistantState::Listening { .. })).await;
    assert_eq!(words(&user), ["skyplane.dev", "Siobhan"]);
    // Doing it again does not make it typed.
    user.order(Order::Repeat);
    until(|| user.world.model.contexts.lock().unwrap().len() == 5).await;
    user.view_until(|view| matches!(view.state, AssistantState::Idle | AssistantState::Listening { .. })).await;
    assert_eq!(words(&user), ["skyplane.dev", "Siobhan"]);
}

#[tokio::test]
async fn a_pinned_instruction_that_waited_for_the_screen_was_not_typed() {
    let user = careful_user(world(model()));
    let pinned = "Compare exampel.com";
    user.order(Order::Run(pinned.into()));
    user.view_until(|view| view.request.is_some()).await;
    user.order(Order::ShareScreen(Some(pinned.into())));
    until(|| user.world.model.contexts.lock().unwrap().len() == 1).await;
    user.view_until(|view| view.state == AssistantState::Idle).await;
    assert!(words(&user).is_empty(), "{:?}", words(&user));

    user.order(Order::Submit("Compare example.com".into()));
    until(|| user.world.model.contexts.lock().unwrap().len() == 2).await;
    user.view_until(|view| view.state == AssistantState::Idle).await;
    assert_eq!(words(&user), ["example.com"]);
}
