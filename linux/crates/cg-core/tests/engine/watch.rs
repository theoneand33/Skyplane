//! Watching for something in the background. How the user hears about it is in `tests/assistant/watching.rs`.

use crate::support::*;
use cg_core::engine::{EngineConfig, TurnEnd, WatchEvent};
use cg_core::models::{AssistantState, DesktopAction, DesktopActionKind as Kind, ModelDecision, TurnContext};
use cg_core::ports::{CaptureError, Download, ProviderError};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::time::SystemTime;
use tokio::sync::mpsc::UnboundedReceiver;

const GOAL: &str = "the download of ubuntu.iso in Firefox has finished";

fn quick(config: &mut EngineConfig) {
    config.watch.poll = ms(3);
    config.watch.min_pause = ms(6);
    config.watch.max_pause = ms(40);
    config.observation.base_backoff = ms(5);
}

fn watch(goal: &str) -> DesktopAction {
    DesktopAction { text: Some(goal.into()), ..DesktopAction::new(Kind::Watch) }
}

fn is_look(context: &TurnContext) -> bool {
    context.task_id == 0
}

/// Watches when it is asked to, and tells by `look` whether it has happened.
fn watcher(look: impl Fn(&TurnContext) -> Result<ModelDecision, ProviderError> + Send + Sync + 'static) -> Setup {
    let model = Model::answering(move |context| if is_look(context) { look(context) } else { Ok(done(vec![watch(GOAL)])) });
    world(model).showing(in_app("Firefox", "org.mozilla.firefox")).config(quick)
}

/// It has happened once the window says "complete".
fn when_complete() -> Setup {
    watcher(|context| {
        let is_complete = context.frame.ax_summary.contains("complete");
        Ok(if is_complete { say("ubuntu.iso is there.", done(vec![])) } else { check(vec![wait(10)]) })
    })
}

fn looks(world: &World) -> usize {
    world.model.contexts.lock().unwrap().iter().filter(|context| is_look(context)).count()
}

async fn over(events: &mut UnboundedReceiver<WatchEvent>) -> String {
    let search = async {
        loop {
            if let WatchEvent::Over(message) = events.recv().await.expect("the engine is gone") {
                return message;
            }
        }
    };
    tokio::time::timeout(ms(5_000), search).await.expect("nobody was told")
}

fn notified(world: &World) -> Vec<String> {
    let executed = world.desktop.executed.lock().unwrap();
    let texts = executed.iter().filter(|(action, _)| action.kind == Kind::SystemNotify);
    texts.filter_map(|(action, _)| action.text.clone()).collect()
}

fn file(name: &str, is_partial: bool) -> Download {
    Download { name: name.into(), bytes: 1_000, changed: SystemTime::now(), is_partial }
}

#[tokio::test(start_paused = true)]
async fn the_user_is_told_once_it_has_happened_and_can_work_until_then() {
    let world = when_complete().start();
    let mut events = world.engine.subscribe_watches();
    let result = world.engine.submit("Tell me when this download finishes", None).await;
    assert_eq!((result.end, result.steps), (TurnEnd::Succeeded, 1), "the turn does not wait for it");
    assert_eq!(world.engine.watches()[0].goal, GOAL);
    until(|| looks(&world) == 1).await;
    assert_eq!(world.engine.state(), AssistantState::Idle);
    // The user takes the mouse, which ends a turn but no watch.
    world.engine.notify_user_input(false).await;
    world.screen.change(|now| now.ax_summary = "Download complete".into());
    assert_eq!(over(&mut events).await, "ubuntu.iso is there.");
    assert_eq!(notified(&world), ["ubuntu.iso is there."]);
    let history: Vec<_> = world.memory.action_log().unwrap().into_iter().map(|entry| entry.text).collect();
    assert_eq!(history, ["Showed the notification “ubuntu.iso is there.”"]);
    assert!(world.engine.watches().is_empty());
    let seen = looks(&world);
    world.screen.change(|now| now.ax_summary = "Something else".into());
    tokio::time::sleep(ms(60)).await;
    assert_eq!(looks(&world), seen, "it is over");
    let contexts = world.model.contexts.lock().unwrap();
    let look = contexts.iter().find(|context| is_look(context)).unwrap();
    assert!(look.user_instruction.contains(GOAL) && look.user_instruction.contains("Tell me when this download finishes"));
}

#[tokio::test(start_paused = true)]
async fn a_screen_without_news_is_not_paid_for_again() {
    let world = when_complete().start();
    world.engine.submit("Tell me when it is done", None).await;
    until(|| looks(&world) == 1).await;
    tokio::time::sleep(ms(80)).await;
    assert_eq!(looks(&world), 1);
    // The hash of the picture stays the same for something this small.
    world.screen.change(|now| now.jpeg = Arc::from([1, 2, 3]));
    until(|| looks(&world) == 2).await;
}

#[tokio::test(start_paused = true)]
async fn an_unchanged_screen_is_looked_at_again_after_a_while() {
    let world = when_complete().config(|config| config.watch.max_still = ms(30)).start();
    world.engine.submit("Tell me when it is done", None).await;
    until(|| looks(&world) >= 3).await;
}

#[tokio::test(start_paused = true)]
async fn the_model_says_how_long_a_look_can_wait() {
    let world = watcher(|_| Ok(check(vec![wait(400)]))).config(|config| config.watch.max_pause = ms(500)).start();
    world.engine.submit("Tell me when it is done", None).await;
    until(|| looks(&world) == 1).await;
    world.screen.change(|now| now.ax_summary = "1 %".into());
    tokio::time::sleep(ms(150)).await;
    assert_eq!(looks(&world), 1);
    until(|| looks(&world) == 2).await;
}

#[tokio::test(start_paused = true)]
async fn a_download_is_noticed_behind_another_window() {
    let look = |context: &TurnContext| {
        let is_there = context.memory_context.contains("\"ubuntu.iso\": 1000 bytes, has its final name");
        Ok(if is_there { say("ubuntu.iso is there.", done(vec![])) } else { check(vec![wait(60_000)]) })
    };
    let world = watcher(look).config(|config| config.watch.max_pause = ms(60_000)).start();
    let old = Download { changed: SystemTime::UNIX_EPOCH, ..file("old.zip", false) };
    *world.desktop.downloads.lock().unwrap() = vec![old.clone(), file("ubuntu.iso.part", true)];
    let mut events = world.engine.subscribe_watches();
    world.engine.submit("Tell me when this download finishes", None).await;
    until(|| looks(&world) == 1).await;
    // A private window is never shown, but what is in the folder says enough.
    world.screen.change(|now| (now.frontmost_app, now.window_title) = ("Firefox".into(), "Sign in - Bank".into()));
    *world.desktop.downloads.lock().unwrap() = vec![old, file("ubuntu.iso", false)];
    assert_eq!(over(&mut events).await, "ubuntu.iso is there.");
    let contexts = world.model.contexts.lock().unwrap();
    let last = contexts.last().unwrap();
    assert!(last.frame.jpeg.is_empty() && last.frame.window_title.is_empty() && last.frame.ax_summary.is_empty());
    assert!(contexts.iter().all(|context| !context.memory_context.contains("old.zip")), "it has nothing to do with it");
}

#[tokio::test(start_paused = true)]
async fn private_windows_are_not_shown_unless_they_are_what_the_user_asked_about() {
    let page = cg_core::models::ScreenFrame { ax_summary: "Link \"Log in\"".into(), ..in_app("Firefox", "org.mozilla.firefox") };
    let world = watcher(|_| Ok(check(vec![wait(1)]))).showing(page).start();
    world.engine.submit("Tell me when it is done", None).await;
    until(|| looks(&world) == 1).await;
    world.screen.change(|now| now.window_title = "Checkout".into());
    tokio::time::sleep(ms(20)).await;
    let seen = looks(&world);
    world.screen.change(|now| now.ax_summary = "Card number".into());
    tokio::time::sleep(ms(80)).await;
    assert_eq!(looks(&world), seen);
}

#[tokio::test(start_paused = true)]
async fn an_instruction_comes_first() {
    let world = watcher(|_| Ok(say("Done.", done(vec![])))).thinking(ms(120)).start();
    let mut events = world.engine.subscribe_watches();
    world.engine.submit("Tell me when it is done", None).await;
    until(|| looks(&world) == 1).await;
    let result = world.engine.submit("Something else", None).await;
    assert_eq!(result.end, TurnEnd::Succeeded);
    assert_eq!(*world.model.completed.lock().unwrap(), 2, "the look made way");
    // The same look may be under way again by now.
    let contexts = world.model.contexts.lock().unwrap().clone();
    let told = &contexts.iter().rfind(|context| !is_look(context)).unwrap().memory_context;
    assert!(told.contains("[Watching in the background]") && told.contains(GOAL), "{told}");
    assert_eq!(over(&mut events).await, "Done.");
}

#[tokio::test(start_paused = true)]
async fn proposals_and_secrets_from_the_screen_go_nowhere() {
    let is_calm = Arc::new(AtomicBool::new(false));
    let calm = is_calm.clone();
    let world = watcher(move |_| {
        Ok(if calm.load(SeqCst) {
            say("password: hunter2", done(vec![]))
        } else {
            say("Clicking now.", done(vec![click(1.0, 2.0)]))
        })
    })
    .start();
    let mut events = world.engine.subscribe_watches();
    world.engine.submit("Tell me when it is done", None).await;
    until(|| looks(&world) == 1).await;
    tokio::time::sleep(ms(20)).await;
    assert_eq!((world.engine.watches().len(), world.desktop.kinds()), (1, vec![]));
    is_calm.store(true, SeqCst);
    world.screen.change(|now| now.ax_summary = "Other".into());
    assert_eq!(over(&mut events).await, format!("Skyplane saw that {GOAL}."));
}

#[tokio::test(start_paused = true)]
async fn the_user_hears_when_nobody_watches_any_more() {
    let lost = || Err(ProviderError::UserFacing("Sign in again.".into()));
    let world = watcher(move |_| lost()).config(|config| config.watch.max_failures = 3).start();
    let mut events = world.engine.subscribe_watches();
    world.engine.submit("Tell me when it is done", None).await;
    assert!(over(&mut events).await.ends_with("Sign in again."));
    assert_eq!((looks(&world), notified(&world).len()), (3, 1));

    let world = when_complete().config(|config| config.watch.max_length = ms(40)).start();
    let mut events = world.engine.subscribe_watches();
    world.engine.submit("Tell me when it is done", None).await;
    assert!(over(&mut events).await.starts_with("It took too long"));
}

#[tokio::test(start_paused = true)]
async fn a_stopped_watch_says_nothing() {
    let world = watcher(|_| Ok(say("Done.", done(vec![])))).thinking(ms(60)).start();
    world.engine.submit("Tell me when it is done", None).await;
    until(|| looks(&world) == 1).await;
    assert_eq!(world.engine.stop_watching(|_| true), 1);
    tokio::time::sleep(ms(100)).await;
    assert!(notified(&world).is_empty() && world.engine.watches().is_empty());
    // The next one is not held up by the look that was stopped.
    let mut events = world.engine.subscribe_watches();
    world.engine.submit("Tell me when it is done", None).await;
    assert_eq!(over(&mut events).await, "Done.");
}

#[tokio::test(start_paused = true)]
async fn a_watch_without_a_goal_is_refused() {
    let model = Model::script(vec![done(vec![watch(" ")]), say("Which download?", ModelDecision::default())]);
    let (world, result) = world(model).config(quick).run("Tell me when it is done").await;
    assert_eq!((result.end, result.reply.as_str()), (TurnEnd::Failed, "Which download?"));
    assert!(world.engine.watches().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_download_is_noticed_while_the_screen_is_locked() {
    let world = watcher(|context| {
        let is_there = context.memory_context.contains("\"ubuntu.iso\"");
        Ok(if is_there { say("ubuntu.iso is there.", done(vec![])) } else { check(vec![wait(10)]) })
    })
    .start();
    let mut events = world.engine.subscribe_watches();
    world.engine.submit("Tell me when this download finishes", None).await;
    until(|| looks(&world) == 1).await;
    world.screen.latest.lock().unwrap().extend((0..10_000).map(|_| Err(CaptureError("Screen capture blocked".into()))));
    tokio::time::sleep(ms(60)).await;
    assert_eq!(looks(&world), 1, "a locked screen alone is no news");
    *world.desktop.downloads.lock().unwrap() = vec![file("ubuntu.iso", false)];
    assert_eq!(over(&mut events).await, "ubuntu.iso is there.");
    assert!(world.model.contexts.lock().unwrap().last().unwrap().frame.jpeg.is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_secret_hides_even_the_window_that_the_user_asked_about() {
    for summary in ["Building", "Link \"Log in\""] {
        let window = cg_core::models::ScreenFrame { ax_summary: summary.into(), ..in_app("Firefox", "org.mozilla.firefox") };
        let world = watcher(|_| Ok(check(vec![wait(1)]))).showing(window).start();
        world.engine.submit("Tell me when it is done", None).await;
        until(|| looks(&world) == 1).await;
        world.screen.change(|now| now.ax_summary = format!("{summary} AKIA{}", "ABCDEFGH12345678"));
        tokio::time::sleep(ms(80)).await;
        assert_eq!(looks(&world), 1, "{summary}");
    }
}
