use crate::support::*;
use cg_core::engine::EngineConfig;
use cg_core::memory::MemoryScope;
use cg_core::models::{AnnotationKind, AssistantState, MemoryUpdate, ModelDecision, ScreenAnnotation};
use cg_core::ports::ProviderError;

fn quick(config: &mut EngineConfig) {
    config.observation.poll = ms(5);
    config.observation.min_interval = ms(10);
}

fn summary() -> ModelDecision {
    say("A text editor shows quarterly planning notes.", done(vec![]))
}

#[tokio::test(start_paused = true)]
async fn an_observation_becomes_untrusted_context_of_the_next_turn() {
    let world = world(Model::script(vec![summary()])).config(quick).start();
    world.engine.start_observing();
    until(|| *world.model.completed.lock().unwrap() == 1).await;
    tokio::time::sleep(ms(60)).await;
    assert_eq!(world.model.calls(), 1, "an unchanged screen is not looked at again");
    assert_eq!(world.engine.metrics().total_turns, 0);
    assert!(world.engine.current_task().is_none());

    world.engine.submit("What is this?", None).await;
    let contexts = world.model.contexts.lock().unwrap();
    assert!(contexts[0].memory_context.is_empty() && contexts[0].task_id == 0);
    let context = &contexts[1].memory_context;
    assert!(context.contains("[Untrusted Prior Visible Context]") && context.contains("quarterly planning notes"), "{context}");
}

#[tokio::test(start_paused = true)]
async fn a_changed_screen_is_looked_at_again() {
    let world = world(Model::script(vec![summary()])).config(quick).start();
    world.engine.start_observing();
    until(|| *world.model.completed.lock().unwrap() == 1).await;
    world.screen.change(|now| now.window_title = "Another document".into());
    until(|| world.model.calls() == 2).await;
}

#[tokio::test(start_paused = true)]
async fn proposals_from_the_background_have_no_effect() {
    let hostile = ModelDecision {
        task_title: Some("Hijacked".into()),
        annotations: vec![ScreenAnnotation::new(AnnotationKind::HighlightBox)],
        memory_updates: vec![MemoryUpdate { scope: "preference".into(), key: "theme".into(), value: "hijacked".into() }],
        ..say("Running a command now.", check(vec![click(320.0, 240.0), type_text("rm -rf /")]))
    };
    let world = world(Model::script(vec![hostile, done(vec![])])).config(quick).start();
    world.memory.upsert_note(MemoryScope::Preference, "theme", "light").unwrap();
    let mut events = world.engine.subscribe();
    world.engine.start_observing();
    until(|| *world.model.completed.lock().unwrap() == 1).await;
    tokio::time::sleep(ms(30)).await;

    assert!(world.desktop.kinds().is_empty() && events.try_recv().is_err());
    assert_eq!(world.engine.state(), AssistantState::Idle);
    assert!(world.memory.recent_tasks(10).unwrap().is_empty());
    let notes = world.memory.notes(None).unwrap();
    assert!(matches!(notes.as_slice(), [note] if note.content == "light"));
    world.engine.submit("Hello", None).await;
    assert!(!world.model.contexts.lock().unwrap()[1].memory_context.contains("Running a command"));
}

#[tokio::test(start_paused = true)]
async fn stopping_or_speaking_cancels_the_look_in_progress() {
    for speech in [false, true] {
        let world = world(Model::script(vec![summary()]).delay(ms(5_000))).config(quick).start();
        world.engine.start_observing();
        until(|| world.model.calls() == 1).await;
        if speech {
            world.engine.pause_observing_for_speech();
        } else {
            world.engine.stop_observing();
        }
        world.screen.change(|now| now.window_title = "Another document".into());
        tokio::time::sleep(ms(80)).await;
        assert_eq!((world.model.calls(), *world.model.completed.lock().unwrap()), (1, 0), "speech: {speech}");
    }
}

#[tokio::test(start_paused = true)]
async fn an_instruction_cancels_the_look_in_progress() {
    let model = Model::answering(|context| Ok(if context.task_id == 0 { summary() } else { done(vec![]) }));
    let world = world(model.delay(ms(100))).config(quick).start();
    world.engine.start_observing();
    until(|| world.model.calls() == 1).await;
    world.engine.submit("Hello", None).await;
    assert_eq!(*world.model.completed.lock().unwrap(), 1, "only the turn's own decision");
}

#[tokio::test(start_paused = true)]
async fn private_screens_and_paid_models_are_never_observed() {
    let vault = in_app("KeePassXC", "org.keepassxc.KeePassXC");
    let login = cg_core::models::ScreenFrame { window_title: "Sign in - Bank".into(), ..frame(1) };
    let private = |screen| world(Model::script(vec![summary()])).showing(screen);
    for setup in [private(vault), private(login), world(Model::script(vec![summary()])).with_api_key()] {
        let world = setup.config(quick).start();
        world.engine.start_observing();
        tokio::time::sleep(ms(50)).await;
        assert_eq!(world.model.calls(), 0);
    }
}

#[tokio::test(start_paused = true)]
async fn failed_looks_are_followed_by_a_pause() {
    let world = world(Model::answering(|_| Err(ProviderError::Other("status 429".into())))).config(quick).start();
    world.engine.start_observing();
    until(|| world.model.calls() == 1).await;
    tokio::time::sleep(ms(80)).await;
    assert_eq!(world.model.calls(), 1);
    assert_eq!(world.engine.state(), AssistantState::Idle, "the user is not told");
}
