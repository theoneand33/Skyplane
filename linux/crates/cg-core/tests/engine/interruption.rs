use crate::support::*;
use cg_core::engine::TurnEnd;
use cg_core::memory::TaskState;
use cg_core::models::{AssistantState, DesktopActionKind as Kind, TurnEvent};

#[tokio::test(start_paused = true)]
async fn an_interruption_cancels_at_once_and_nothing_runs_later() {
    let world = world(Model::script(vec![say("Clicking now", done(vec![click(100.0, 100.0)]))]).delay(ms(300))).start();
    let mut events = world.engine.subscribe();
    let turn = world.submit("Click the old button");
    until(|| world.model.calls() == 1).await;

    assert!(world.engine.interrupt("User said stop").await < 100.0);
    let result = turn.await.unwrap();
    assert_eq!((result.end, result.reply.as_str()), (TurnEnd::Cancelled, "Cancelled"));
    assert!(world.desktop.kinds().is_empty());
    assert_eq!(*world.desktop.released.lock().unwrap(), 1);
    assert_eq!(world.task_state(&result), TaskState::Interrupted);
    let work = world.memory.unfinished(result.task_id).unwrap().unwrap();
    assert_eq!((work.instruction.as_str(), work.reason.as_deref()), ("Click the old button", Some("User said stop")));
    assert!(work.steps.is_empty());

    let heard: Vec<_> = std::iter::from_fn(|| events.try_recv().ok()).collect();
    let after = heard.iter().skip_while(|e| !matches!(e, TurnEvent::Interrupted { .. })).skip(1).collect::<Vec<_>>();
    assert!(matches!(after.as_slice(), [TurnEvent::StateChanged(AssistantState::Idle)]), "{after:?}");
}

#[tokio::test(start_paused = true)]
async fn a_new_instruction_replaces_the_running_one() {
    let model = Model::answering(|context| {
        Ok(done(vec![type_text(if context.user_instruction.contains("CORRECTED") { "CORRECTED" } else { "OBSOLETE" })]))
    });
    let world = world(model.delay(ms(60))).start();
    let first = world.submit("Write OBSOLETE");
    until(|| world.model.calls() == 1).await;
    let second = world.engine.submit("Write CORRECTED instead", None).await;
    assert_eq!((first.await.unwrap().end, second.end), (TurnEnd::Cancelled, TurnEnd::Succeeded));
    let executed = world.desktop.executed.lock().unwrap();
    assert_eq!(executed.iter().map(|(action, _)| action.text.as_deref()).collect::<Vec<_>>(), [Some("CORRECTED")]);
}

#[tokio::test(start_paused = true)]
async fn touching_the_mouse_stops_the_pointer_before_it_presses() {
    for streaming in [false, true] {
        let model = Model::script(vec![done(vec![click(120.0, 200.0)])]);
        let world = world(if streaming { model.streaming() } else { model }).glide(Some(ms(2_000))).start();
        let turn = world.submit("Click");
        until(|| world.desktop.log().contains(&"glide:click".to_owned())).await;
        // Give a streamed decision time to arrive, so the turn waits for the started action.
        tokio::time::sleep(ms(30)).await;
        world.engine.notify_user_input(false).await;
        assert_eq!(turn.await.unwrap().end, TurnEnd::Cancelled);
        assert_eq!(world.desktop.log(), ["glide:click", "glide-cancelled"], "streaming: {streaming}");
    }
}

#[tokio::test(start_paused = true)]
async fn the_next_turn_leaves_the_mouse_alone_until_the_user_has_let_go() {
    let world = world(Model::script(vec![done(vec![click(120.0, 200.0)])])).config(|c| c.user_quiet = ms(150)).start();
    let started = tokio::time::Instant::now();
    world.engine.notify_user_input(false).await;
    assert_eq!(world.engine.submit("Click", None).await.end, TurnEnd::Succeeded);
    assert!(started.elapsed() >= ms(150));
}

#[tokio::test(start_paused = true)]
async fn an_interruption_while_the_result_is_checked_cancels_the_turn() {
    let world = world(Model::script(vec![check(vec![type_text("hello")])])).config(|c| c.settle = ms(2_000)).start();
    let turn = world.submit("Type and check");
    until(|| world.engine.state() == AssistantState::Verifying).await;
    assert!(world.engine.interrupt("Stop").await < 100.0);
    assert_eq!(turn.await.unwrap().end, TurnEnd::Cancelled);
    let metrics = world.engine.metrics();
    assert_eq!((metrics.cancelled_turns, metrics.succeeded_turns), (1, 0));
}

#[tokio::test(start_paused = true)]
async fn an_interrupted_wait_stays_interrupted() {
    let world = world(Model::script(vec![check(vec![wait(2_000)])])).start();
    let turn = world.submit("Wait for the export");
    until(|| world.desktop.count(Kind::Wait) == 1).await;
    world.engine.interrupt("User stopped").await;
    let result = turn.await.unwrap();
    assert_eq!((result.end, world.task_state(&result)), (TurnEnd::Cancelled, TaskState::Interrupted));
}

#[tokio::test(start_paused = true)]
async fn pausing_stops_the_turn_until_the_next_instruction() {
    let world = world(Model::script(vec![done(vec![])]).delay(ms(50))).start();
    let turn = world.submit("Hello");
    until(|| world.model.calls() == 1).await;
    world.engine.pause().await;
    assert_eq!(turn.await.unwrap().end, TurnEnd::Cancelled);
    assert_eq!(world.engine.state(), AssistantState::Paused);
    world.engine.resume();
    assert_eq!(world.engine.state(), AssistantState::Idle);
    assert_eq!(world.engine.submit("Hello", None).await.end, TurnEnd::Succeeded);
}

#[tokio::test(start_paused = true)]
async fn a_caller_that_stops_waiting_does_not_stop_the_turn() {
    let world = world(Model::script(vec![done(vec![click(1.0, 1.0)])]).delay(ms(30))).start();
    assert!(tokio::time::timeout(ms(10), world.engine.submit("Click", None)).await.is_err());
    until(|| world.engine.state() == AssistantState::Idle && world.desktop.kinds() == [Kind::Click]).await;
}
