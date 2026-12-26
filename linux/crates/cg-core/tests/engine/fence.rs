use crate::support::*;
use cg_core::engine::{TurnEnd, TurnResult};
use cg_core::models::{DesktopActionKind, DisplayDescriptor, ModelDecision, ScreenFrame};
use cg_core::ports::CaptureError;

async fn click_with_frames(decided_on: ScreenFrame, before_input: Result<ScreenFrame, CaptureError>) -> (World, TurnResult) {
    let model = Model::script(vec![done(vec![click(320.0, 310.0)]), say("Looked again.", done(vec![]))]);
    let world = world(model).start();
    world.screen.latest.lock().unwrap().push_back(Err(CaptureError("not running yet".into())));
    let then = decided_on.sequence;
    world.screen.fresh.lock().unwrap().extend([Ok(decided_on), before_input]);
    world.screen.change(|now| now.sequence = then + 1);
    let result = world.engine.submit("Click Save", None).await;
    (world, result)
}

#[tokio::test(start_paused = true)]
async fn a_changed_screen_is_looked_at_again_before_any_click() {
    let model = Model::script(vec![done(vec![click(300.0, 300.0)]), done(vec![click(500.0, 500.0)])]);
    let setup = world(model);
    let world = setup.start();
    let mut changed = frame(100);
    changed.perceptual_hash = !0;
    world.screen.latest.lock().unwrap().push_back(Ok(frame(1)));
    world.screen.fresh.lock().unwrap().push_back(Ok(changed));
    let result = world.engine.submit("Click Save", None).await;
    assert_eq!((result.end, result.steps), (TurnEnd::Succeeded, 2));
    assert_eq!(world.engine.metrics().stale_frame_rejections, 1);
    let executed = world.desktop.executed.lock().unwrap();
    assert_eq!(executed.iter().map(|(action, _)| action.x).collect::<Vec<_>>(), [Some(500.0)]);
}

#[tokio::test(start_paused = true)]
async fn small_visual_changes_do_not_stop_a_click() {
    let (world, result) = click_with_frames(frame(10), Ok(ScreenFrame { perceptual_hash: 0b11_1111_1111, ..frame(11) })).await;
    assert_eq!((result.end, result.steps, world.desktop.kinds().len()), (TurnEnd::Succeeded, 1, 1));
}

#[tokio::test(start_paused = true)]
async fn an_old_frame_is_still_good_when_nothing_at_all_changed() {
    for age in [12_000.0, 24_000.0] {
        let (world, result) = click_with_frames(aged(age, frame(10)), Ok(frame(11))).await;
        assert_eq!((result.end, result.steps), (TurnEnd::Succeeded, 1), "{age}");
        assert_eq!(world.desktop.kinds().len(), 1);
    }
}

#[tokio::test(start_paused = true)]
async fn any_changed_or_missing_detail_makes_an_old_frame_useless() {
    let old = || aged(12_000.0, frame(10));
    let other_display = DisplayDescriptor { id: 2, ..display() };
    let blank = |change: fn(&mut ScreenFrame)| {
        let (mut then, mut now) = (old(), frame(11));
        change(&mut then);
        change(&mut now);
        (then, Ok(now))
    };
    let cases = [
        ("no newer capture", (old(), Ok(frame(10)))),
        ("the new capture is old too", (old(), Ok(aged(11_000.0, frame(11))))),
        ("no app name", blank(|f| f.frontmost_app = "  ".into())),
        ("no app id", blank(|f| f.frontmost_app_id = String::new())),
        ("no window title", blank(|f| f.window_title = " ".into())),
        ("no accessibility summary", blank(|f| f.ax_summary = " \n ".into())),
        ("other title", (old(), Ok(ScreenFrame { window_title: "Draft *".into(), ..frame(11) }))),
        ("other app", (old(), Ok(ScreenFrame { frontmost_app_id: "org.kde.kate".into(), ..frame(11) }))),
        ("other image size", (old(), Ok(ScreenFrame { image_width: 1280, ..frame(11) }))),
        ("other display", (old(), Ok(ScreenFrame { display: other_display, ..frame(11) }))),
        ("one bit of the hash", (old(), Ok(ScreenFrame { perceptual_hash: 1, ..frame(11) }))),
        ("other accessibility summary", (old(), Ok(ScreenFrame { ax_summary: "[0] Button \"Cancel\"".into(), ..frame(11) }))),
        ("capture failed", (old(), Err(CaptureError("Temporary".into())))),
    ];
    for (case, (decided_on, before_input)) in cases {
        let (world, result) = click_with_frames(decided_on, before_input).await;
        assert_eq!((result.end, result.steps), (TurnEnd::Succeeded, 2), "{case}: the model must look again");
        assert!(world.desktop.kinds().is_empty(), "{case}");
        assert!(result.outcomes[0].skipped_due_to_stale_frame, "{case}");
        assert_eq!(world.engine.metrics().stale_frame_rejections, 1, "{case}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_frame_past_the_limit_ends_the_turn() {
    let (world, result) = click_with_frames(aged(26_000.0, frame(20)), Ok(frame(21))).await;
    assert_eq!((result.end, result.reply.as_str(), result.steps), (TurnEnd::Failed, "Screen capture expired before acting.", 1));
    assert!(world.desktop.kinds().is_empty() && result.outcomes[0].skipped_due_to_stale_frame);
    assert_eq!(*world.screen.fresh_calls.lock().unwrap(), 1, "there is nothing to compare such a frame with");
}

#[tokio::test(start_paused = true)]
async fn only_the_first_look_may_use_a_streamed_frame_and_only_a_recent_one() {
    for (age, seen_first, captures) in [(80.0, 5, 2), (300.0, 6, 3)] {
        let model = Model::script(vec![check(vec![type_text("hi")]), done(vec![])]);
        let world = world(model).start();
        world.screen.latest.lock().unwrap().push_back(Ok(aged(age, frame(5))));
        if age > 250.0 {
            world.screen.fresh.lock().unwrap().push_back(Ok(frame(6)));
        }
        let result = world.engine.submit("Type hi", None).await;
        assert_eq!(result.end, TurnEnd::Succeeded);
        assert_eq!(world.model.contexts.lock().unwrap()[0].frame.sequence, seen_first);
        assert_eq!(*world.screen.fresh_calls.lock().unwrap(), captures, "before input, and after it for the next look");
    }
}

#[tokio::test(start_paused = true)]
async fn a_capture_failure_is_shown_as_an_error() {
    let world = world(Model::script(vec![done(vec![])])).start();
    let lost = || Err(CaptureError("no permission".into()));
    world.screen.latest.lock().unwrap().push_back(lost());
    world.screen.fresh.lock().unwrap().push_back(lost());
    let result = world.engine.submit("Hello", None).await;
    assert_eq!((result.end, result.reply.as_str()), (TurnEnd::Failed, "Screen capture failed: no permission"));
    assert_eq!(world.model.calls(), 0);
}

#[tokio::test(start_paused = true)]
async fn an_action_is_checked_against_the_screen_that_a_watching_model_saw_last() {
    let later = |hash: u64| ScreenFrame { perceptual_hash: hash, ..frame(2) };
    // The screen has changed since the question. What counts is whether the model has seen that.
    for (seen, clicks) in [(later(u64::MAX), 1), (later(0), 0)] {
        let decision = ModelDecision { seen: Some(Box::new(seen)), ..done(vec![click(10.0, 10.0)]) };
        let world = world(Model::script(vec![decision, done(vec![])])).start();
        world.screen.latest.lock().unwrap().push_back(Ok(frame(1)));
        world.screen.change(|now| now.perceptual_hash = u64::MAX);
        world.engine.submit("Click it", None).await;
        assert_eq!(world.desktop.count(DesktopActionKind::Click), clicks);
    }
}
