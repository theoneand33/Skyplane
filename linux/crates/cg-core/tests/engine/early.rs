//! What happens while the model still writes: actions that follow each other, and text that is typed as
//! it comes.

use crate::support::*;
use cg_core::engine::TurnEnd;
use cg_core::key_chord::Modifier;
use cg_core::models::{DesktopAction, DesktopActionKind as Kind, Field, ModelDecision, ScreenFrame};
use cg_core::ports::{DecisionChunk, ProviderError};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::time::Instant;

const LETTER: &str = "Dear Anna, thank you for the invitation. I will be there at noon.";

fn search() -> Option<Field> {
    field("Search", 100.0, 100.0)
}

fn click_search() -> DesktopAction {
    click(140.0, 112.0)
}

fn set_focus(screen: &mut ScreenFrame, focused: Option<Field>) {
    screen.ground.as_mut().unwrap().field = focused;
}

fn whole(index: usize, action: DesktopAction) -> (Duration, DecisionChunk) {
    (Duration::ZERO, DecisionChunk::Action { action, index })
}

/// The text of an action as it grows, five characters at a time, without its end.
fn growing(index: usize, text: &str) -> Vec<(Duration, DecisionChunk)> {
    let ends = text.char_indices().map(|(at, _)| at).skip(1).step_by(5);
    ends.map(|end| (Duration::ZERO, DecisionChunk::Text { text: text[..end].into(), index })).collect()
}

fn in_slack() -> ScreenFrame {
    ScreenFrame { frontmost_app: "Slack".into(), frontmost_app_id: "com.slack.Slack".into(), ..form(search()) }
}

/// Gives these answers in order. `Err` is one that nobody can read.
fn answers(answers: Vec<Result<ModelDecision, &'static str>>) -> Model {
    let next = Mutex::new(answers.into_iter());
    Model::answering(move |_| {
        let answer = next.lock().unwrap().next().unwrap_or_else(|| Ok(done(vec![])));
        answer.map_err(|message| ProviderError::Other(message.into()))
    })
}

#[tokio::test(start_paused = true)]
async fn a_whole_search_runs_before_the_answer_is_complete() {
    let actions = vec![click_search(), type_text(LETTER), press("return", &[])];
    let mut parts = vec![whole(0, actions[0].clone())];
    parts.extend(growing(1, LETTER));
    parts.extend([whole(1, actions[1].clone()), whole(2, actions[2].clone())]);
    let model = Model::script(vec![done(actions)]).writing(parts).delay(ms(300));
    let focus = |action: &DesktopAction, screen: &mut ScreenFrame| {
        if action.kind == Kind::Click {
            set_focus(screen, search());
        }
    };
    let world = world(model).showing(form(None)).on_action(focus).start();
    let turn = world.submit("Search");
    until(|| world.desktop.kinds().len() == 3).await;
    assert_eq!(*world.model.completed.lock().unwrap(), 0, "the model is still writing");
    let result = turn.await.unwrap();
    assert_eq!((result.end, result.steps, result.outcomes.len()), (TurnEnd::Succeeded, 1, 3));
    assert!(result.outcomes.iter().all(|outcome| outcome.succeeded), "{:?}", result.outcomes);
    assert_eq!(result.outcomes[1].detail, format!("Typed {} chars", LETTER.len()));
    assert_eq!(world.desktop.kinds(), [Kind::Click, Kind::TypeText, Kind::PressKey]);
    assert_eq!(world.desktop.typed(), LETTER);
}

#[tokio::test(start_paused = true)]
async fn most_of_a_text_is_there_before_the_model_has_written_its_end() {
    let model = Model::script(vec![done(vec![type_text(LETTER)])]).writing(growing(0, LETTER)).delay(ms(300));
    let world = world(model).showing(form(search())).start();
    let turn = world.submit("Write it");
    until(|| world.desktop.typed().len() > LETTER.len() / 2).await;
    assert_eq!(*world.model.completed.lock().unwrap(), 0);
    // The answer is complete, but the part that held the whole action never came. Its rest still does.
    assert_eq!(turn.await.unwrap().end, TurnEnd::Succeeded);
    assert_eq!(world.desktop.typed(), LETTER);
}

#[tokio::test(start_paused = true)]
async fn a_text_that_turns_out_to_be_risky_waits_for_the_user_with_its_risky_part() {
    let command = "To restart the machine, please run sudo reboot in a terminal.";
    let message = "I will be there at five o'clock.\nSee you then, and take care of yourself.";
    for (text, screen, risky) in [(command, form(search()), "sudo"), (message, in_slack(), "\n")] {
        for approved in [true, false] {
            let mut parts = growing(0, text);
            parts.push(whole(0, type_text(text)));
            let model = Model::script(vec![done(vec![type_text(text)])]).writing(parts);
            let world = world(model).showing(screen.clone()).start();
            let turn = world.submit("Draft it");
            let pending = world.confirmation().await;
            assert_eq!(asked_action(&pending).text.as_deref(), Some(text), "the user is shown all of it");
            let before = world.desktop.typed();
            assert!(before.len() >= 12 && text.starts_with(&before) && !before.contains(risky), "{before}");
            world.engine.respond_to_confirmation(&pending.id, approved);
            let result = turn.await.unwrap();
            let last = result.outcomes.last().unwrap();
            if approved {
                assert_eq!((result.end, world.desktop.typed().as_str()), (TurnEnd::Succeeded, text));
            } else {
                assert_eq!((result.reply.as_str(), world.desktop.typed()), ("Action denied.", before.clone()));
                assert!(last.detail.contains(&format!("Only the first {} characters", before.len())), "{}", last.detail);
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn no_text_is_typed_where_it_does_not_belong() {
    type Change = fn(&mut ScreenFrame);
    let cases: [(&str, Change); 4] = [
        ("another field", |screen| set_focus(screen, field("City", 300.0, 100.0))),
        ("no field", |_| {}),
        ("a dialog", |screen| {
            set_focus(screen, search());
            screen.ground.as_mut().unwrap().popups = 1;
        }),
        ("another window", |screen| {
            set_focus(screen, search());
            screen.ground.as_mut().unwrap().window = "2".into();
        }),
    ];
    for (case, change) in cases {
        let mut parts = vec![whole(0, click_search())];
        parts.extend(growing(1, LETTER));
        parts.push(whole(1, type_text(LETTER)));
        let model = Model::script(vec![check(vec![click_search(), type_text(LETTER)]), done(vec![])]).writing(parts);
        let (world, _) = world(model).showing(form(None)).on_action(move |_, screen| change(screen)).run("Search").await;
        assert_eq!((world.desktop.kinds(), world.desktop.typed()), (vec![Kind::Click], String::new()), "{case}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_text_does_not_start_early_once_another_field_has_the_keyboard() {
    let mut parts = growing(0, LETTER);
    parts[0].0 = ms(100);
    let model = Model::script(vec![done(vec![type_text(LETTER)])]).writing(parts).delay(ms(200));
    let world = world(model).showing(form(search())).start();
    let turn = world.submit("Write it");
    until(|| world.model.calls() == 1).await;
    world.screen.change(|now| set_focus(now, field("City", 300.0, 100.0)));
    tokio::time::sleep(ms(200)).await;
    assert_eq!(world.desktop.typed(), "");
    turn.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn no_text_is_typed_on_a_screen_that_the_model_did_not_see() {
    let model = Model::script(vec![check(vec![type_text(LETTER)]), done(vec![])]).writing(growing(0, LETTER));
    let world = world(model).showing(form(search())).start();
    // It changes right after the model got its picture.
    let changed = || Ok(ScreenFrame { window_title: "Another".into(), ..form(search()) });
    world.screen.fresh.lock().unwrap().extend([changed(), changed()]);
    let result = world.engine.submit("Write it").await;
    assert!(result.outcomes[0].skipped_due_to_stale_frame, "{:?}", result.outcomes);
    assert_eq!(world.desktop.typed(), "");
}

#[tokio::test(start_paused = true)]
async fn terminals_get_no_beginning_either() {
    let model = Model::script(vec![done(vec![type_text(LETTER)])]).writing(growing(0, LETTER));
    let konsole = ScreenFrame { frontmost_app: "Konsole".into(), frontmost_app_id: "org.kde.konsole".into(), ..form(search()) };
    let (world, result) = world(model).showing(konsole).run("Write it").await;
    assert_eq!((result.end, world.desktop.typed().as_str()), (TurnEnd::Failed, ""));
}

#[tokio::test(start_paused = true)]
async fn a_text_that_broke_off_is_continued_and_not_typed_twice() {
    for (answer, sends) in [(Err("no JSON object"), LETTER), (Ok(ModelDecision { is_cut: true, ..check(vec![]) }), LETTER)] {
        let model = answers(vec![answer, Ok(done(vec![type_text(sends)]))]).writing(growing(0, &LETTER[..40]));
        let (world, result) = world(model).showing(form(search())).run("Write it").await;
        assert_eq!((result.end, world.desktop.typed().as_str()), (TurnEnd::Succeeded, LETTER), "{:?}", result.outcomes);
        let contexts = world.model.contexts.lock().unwrap();
        let told = &contexts[1].previous_outcomes[0];
        assert!(!told.succeeded && told.detail.starts_with("Only the first "), "{told:?}");
        let log = world.memory.action_log().unwrap();
        let typed: String =
            log.iter().rev().map(|entry| entry.text.trim_start_matches("Typed “").trim_end_matches('”')).collect();
        assert_eq!(typed.replace(' ', ""), LETTER.replace(' ', ""), "the history lists each part once");
        assert!(told.advice.is_some_and(|advice| advice.contains("its whole text again")), "{told:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_text_starts_early_only_in_a_field_that_is_known() {
    let model = Model::script(vec![done(vec![type_text(LETTER)])]).writing(growing(0, LETTER)).delay(ms(300));
    let world = world(model).showing(form(None)).start();
    let turn = world.submit("Write it");
    until(|| world.model.calls() == 1).await;
    tokio::time::sleep(ms(150)).await;
    assert_eq!(world.desktop.kinds().len(), 0);
    turn.await.unwrap();
    assert_eq!((world.desktop.kinds(), world.desktop.typed().as_str()), (vec![Kind::TypeText], LETTER));
}

#[tokio::test(start_paused = true)]
async fn a_text_that_broke_off_does_not_start_again_where_nobody_knows_the_field() {
    let again = || Ok(check(vec![type_text(LETTER)]));
    // The field is gone before the answer breaks off.
    let model = answers(vec![Err("no JSON object"), again(), again()]).writing(growing(0, &LETTER[..40])).delay(ms(50));
    let world = world(model).showing(form(search())).start();
    let turn = world.submit("Write it");
    until(|| world.desktop.typed().len() >= 12).await;
    world.screen.change(|now| set_focus(now, None));
    let result = turn.await.unwrap();
    assert!(LETTER[..40].starts_with(&world.desktop.typed()), "{}", world.desktop.typed());
    assert!(result.outcomes[1].detail.contains("not certain which field"), "{:?}", result.outcomes);
}

#[tokio::test(start_paused = true)]
async fn the_model_hears_which_emoji_were_left_out() {
    const LIST: &str = "- Mid-task corrections, by voice 😀 or by text";
    let mut written = growing(0, LIST);
    written.push(whole(0, type_text(LIST)));
    // Typed while it is written, and once it is whole.
    for parts in [written, Vec::new()] {
        let model = Model::script(vec![done(vec![type_text(LIST)])]).writing(parts);
        let (_, result) = world(model).showing(form(search())).run("Write it").await;
        assert_eq!(result.end, TurnEnd::Succeeded);
        assert!(result.outcomes[0].detail.contains("left out 😀"), "{:?}", result.outcomes);
    }
}

#[tokio::test(start_paused = true)]
async fn an_answer_that_changes_its_mind_stops_the_text() {
    let other = "Dear Anna, thank you, but I cannot come to the party.";
    for last in [type_text(other), click(540.0, 112.0)] {
        let mut parts = growing(0, LETTER);
        parts.push(whole(0, last.clone()));
        let model = Model::script(vec![check(vec![last]), done(vec![])]).writing(parts);
        let (world, result) = world(model).showing(form(search())).run("Write it").await;
        let typed = world.desktop.typed();
        assert!(LETTER.starts_with(&typed), "{typed}");
        assert_eq!(world.desktop.count(Kind::Click), 0);
        assert!(result.outcomes[0].detail.starts_with("Only the first "), "{:?}", result.outcomes);
    }
}

#[tokio::test(start_paused = true)]
async fn an_unreadable_answer_after_nothing_was_done_is_an_error_as_before() {
    let (world, result) = world(answers(vec![Err("no JSON object")])).showing(form(search())).run("Write it").await;
    assert_eq!((result.end, world.desktop.kinds().len(), world.model.calls()), (TurnEnd::Failed, 0, 1));
}

#[tokio::test(start_paused = true)]
async fn a_text_that_was_typed_already_does_not_start_again() {
    let first = Model::answering(|_| Ok(check(vec![type_text(LETTER)])));
    let mut parts = growing(0, LETTER);
    parts.push(whole(0, type_text(LETTER)));
    parts.extend(growing(1, LETTER));
    let (world, _) = world(first.writing(parts)).showing(form(search())).run("Write it").await;
    assert_eq!(world.desktop.typed(), LETTER);
}

#[tokio::test(start_paused = true)]
async fn after_a_long_pause_the_field_has_to_be_the_same() {
    for moves in [false, true] {
        let mut parts = growing(0, LETTER);
        let half = parts.len() / 2;
        parts[half].0 = ms(700);
        parts.push(whole(0, type_text(LETTER)));
        let model = Model::script(vec![check(vec![type_text(LETTER)]), done(vec![])]).writing(parts);
        let world = world(model).showing(form(search())).start();
        let turn = world.submit("Write it");
        until(|| world.desktop.typed().len() >= 12).await;
        if moves {
            world.screen.change(|now| set_focus(now, field("City", 300.0, 100.0)));
        }
        turn.await.unwrap();
        assert_eq!(world.desktop.typed() == LETTER, !moves, "{}", world.desktop.typed());
    }
}

#[tokio::test(start_paused = true)]
async fn stopping_ends_a_text_that_is_still_being_written() {
    let model = Model::script(vec![done(vec![type_text(LETTER)])]).writing(growing(0, &LETTER[..40])).delay(ms(5_000));
    let world = world(model).showing(form(search())).start();
    let turn = world.submit("Write it");
    until(|| world.desktop.typed().len() >= 12).await;
    world.engine.interrupt("Stop").await;
    assert_eq!(turn.await.unwrap().end, TurnEnd::Cancelled);
    let typed = world.desktop.typed();
    tokio::time::sleep(ms(30)).await;
    assert_eq!(world.desktop.typed(), typed);
    let listed = world.memory.action_log().unwrap();
    let why = listed[0].problem.as_deref();
    assert_eq!((listed.len(), why), (2, Some("Stopped, so it may not have happened")), "{listed:?}");
}

/// The first click is aimed at, and its whole action comes after a pause.
fn aiming(aim: DesktopAction, click: DesktopAction) -> Vec<(Duration, DecisionChunk)> {
    let mut last = whole(0, click);
    last.0 = ms(200);
    vec![(Duration::ZERO, DecisionChunk::Aim(aim)), last]
}

#[tokio::test(start_paused = true)]
async fn the_pointer_starts_before_the_reason_is_written_and_the_press_waits_for_it() {
    let go = click(540.0, 112.0);
    let model = Model::script(vec![done(vec![go.clone()])]).writing(aiming(go.clone(), go));
    let world = world(model).showing(form(None)).start();
    let turn = world.submit("Do it");
    until(|| !world.desktop.log().is_empty()).await;
    tokio::time::sleep(ms(60)).await;
    assert_eq!(world.desktop.log(), ["glide:click", "arrived"], "nothing is pressed yet");
    assert_eq!(turn.await.unwrap().end, TurnEnd::Succeeded);
    assert_eq!(world.desktop.log(), ["glide:click", "arrived", "execute:click"]);
}

#[tokio::test(start_paused = true)]
async fn a_click_whose_reason_is_risky_still_waits_for_the_user() {
    let pay = DesktopAction { reason: "Pay now".into(), ..click(540.0, 112.0) };
    let model = Model::script(vec![done(vec![pay.clone()])]).writing(aiming(click(540.0, 112.0), pay));
    let world = world(model).showing(form(None)).start();
    let turn = world.submit("Do it");
    let pending = world.confirmation().await;
    assert_eq!(world.desktop.kinds(), []);
    world.engine.respond_to_confirmation(&pending.id, false);
    assert_eq!(turn.await.unwrap().reply, "Action denied.");
    assert_eq!(world.desktop.kinds(), []);
}

#[tokio::test(start_paused = true)]
async fn a_click_goes_where_the_whole_action_says() {
    let model = Model::script(vec![done(vec![click(540.0, 112.0)])]).writing(aiming(click(5.0, 5.0), click(540.0, 112.0)));
    let (world, _) = world(model).showing(form(None)).run("Do it").await;
    assert_eq!(world.desktop.log(), ["glide:click", "arrived", "glide:click", "arrived", "execute:click"]);
    assert_eq!(world.desktop.executed.lock().unwrap()[0].0.start().unwrap().x, 540.0);
}

#[tokio::test(start_paused = true)]
async fn nothing_is_aimed_at_where_a_click_needs_a_yes_or_is_forbidden() {
    for (app, id) in [("Slack", "com.slack.Slack"), ("KeePassXC", "org.keepassxc.KeePassXC"), ("Konsole", "org.kde.konsole")] {
        let screen = ScreenFrame { frontmost_app: app.into(), frontmost_app_id: id.into(), ..form(None) };
        let model =
            Model::script(vec![say("No.", done(vec![]))]).writing(vec![(Duration::ZERO, DecisionChunk::Aim(click(9.0, 9.0)))]);
        let (world, _) = world(model.delay(ms(40))).showing(screen).run("Do it").await;
        assert_eq!(world.desktop.log().len(), 0, "{app}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_screen_that_changed_after_aiming_is_not_clicked() {
    let go = click(540.0, 112.0);
    let model = Model::script(vec![check(vec![go.clone()]), done(vec![])]).writing(aiming(go.clone(), go));
    let world = world(model).showing(form(None)).start();
    let turn = world.submit("Do it");
    until(|| world.desktop.log().len() == 2).await;
    world.screen.change(|now| now.window_title = "Another".into());
    assert!(turn.await.unwrap().outcomes[0].skipped_due_to_stale_frame);
    assert_eq!(world.desktop.kinds(), []);
}

#[tokio::test(start_paused = true)]
async fn the_look_at_a_result_waits_from_the_action_and_not_from_the_end_of_the_answer() {
    // The answer goes on for 2 s after the click, and the pause of 1 s is over by then. One after the other they would
    // take 3 s, and a click that waited for the answer would leave only the pause.
    for (delay, at_least, at_most) in [(2_000, 1_500, 2_500), (0, 1_000, 5_000)] {
        let go = click(540.0, 112.0);
        // Both write down the time themselves, since a test that watches them notices it late on a busy computer.
        // They keep the `Instant`, since the difference of two `monotonic_ms` can round a wait of 1 s to just below it.
        let (clicked, asked) = (Arc::new(OnceLock::new()), Arc::new(OnceLock::new()));
        let model = Model::answering({
            let (go, clicked, asked) = (go.clone(), clicked.clone(), asked.clone());
            move |_| {
                if clicked.get().is_none() {
                    return Ok(check(vec![go.clone()]));
                }
                asked.get_or_init(Instant::now);
                Ok(done(vec![]))
            }
        });
        let click_time = clicked.clone();
        let world = world(model.writing(vec![whole(0, go)]).delay(ms(delay)))
            .showing(form(None))
            .on_action(move |_, _| {
                click_time.get_or_init(Instant::now);
            })
            .config(|c| c.settle = ms(1_000));
        let (_, result) = world.run("Do it").await;
        assert_eq!(result.end, TurnEnd::Succeeded);
        let passed = asked.get().unwrap().duration_since(*clicked.get().unwrap());
        assert!((ms(at_least)..ms(at_most)).contains(&passed), "{passed:?}");
    }
}

/// The model breaks off in the middle of the letter, and then gives these answers.
fn broken_off(then: Vec<ModelDecision>) -> Model {
    answers([Err("no JSON object")].into_iter().chain(then.into_iter().map(Ok)).collect()).writing(growing(0, &LETTER[..40]))
}

#[tokio::test(start_paused = true)]
async fn a_text_goes_on_also_if_a_menu_opened_meanwhile() {
    let world = world(broken_off(vec![done(vec![type_text(LETTER)])])).showing(form(search())).start();
    let turn = world.submit("Write it");
    until(|| world.desktop.typed().len() >= 12).await;
    world.screen.change(|now| now.ground.as_mut().unwrap().popups = 1);
    assert_eq!((turn.await.unwrap().end, world.desktop.typed().as_str()), (TurnEnd::Succeeded, LETTER));
}

#[tokio::test(start_paused = true)]
async fn a_text_goes_on_after_a_wait() {
    let model = broken_off(vec![check(vec![wait(10)]), done(vec![type_text(LETTER)])]);
    let (world, result) = world(model).showing(form(search())).run("Write it").await;
    assert_eq!((result.end, world.desktop.typed().as_str()), (TurnEnd::Succeeded, LETTER), "{:?}", result.outcomes);
}

#[tokio::test(start_paused = true)]
async fn a_text_goes_on_after_a_picture_that_was_too_old() {
    let screen = Arc::new(OnceLock::<Arc<Screen>>::new());
    let (shown, calls) = (screen.clone(), AtomicUsize::new(0));
    let model = Model::answering(move |_| match calls.fetch_add(1, Ordering::SeqCst) {
        0 => Err(ProviderError::Other("no JSON object".into())),
        1 => {
            shown.get().unwrap().change(|now| now.window_title = "Another".into());
            Ok(check(vec![type_text(LETTER)]))
        }
        _ => Ok(done(vec![type_text(LETTER)])),
    });
    let world = world(model.writing(growing(0, &LETTER[..40]))).showing(form(search())).start();
    assert!(screen.set(world.screen.clone()).is_ok());
    let result = world.submit("Write it").await.unwrap();
    assert!(result.outcomes[1].detail.starts_with("Only the first "), "{:?}", result.outcomes);
    assert_eq!((result.end, world.desktop.typed().as_str()), (TurnEnd::Succeeded, LETTER));
}

#[tokio::test(start_paused = true)]
async fn a_text_whose_cursor_may_have_moved_has_to_be_replaced() {
    let again = || type_text(LETTER);
    let select = press("a", &[Modifier::MAIN_NAME]);
    let model = broken_off(vec![check(vec![click_search(), again()]), done(vec![select, again()])]);
    let (world, result) = world(model).showing(form(search())).run("Write it").await;
    assert!(result.outcomes[2].detail.contains("Select all of the field"), "{:?}", result.outcomes);
    assert_eq!(world.desktop.kinds(), [Kind::TypeText, Kind::Click, Kind::PressKey, Kind::TypeText]);
    assert!(result.end == TurnEnd::Succeeded && world.desktop.typed().ends_with(LETTER));
}

#[tokio::test(start_paused = true)]
async fn a_text_that_keeps_coming_stops_when_another_field_gets_the_keyboard() {
    let mut parts = growing(0, LETTER);
    parts.iter_mut().for_each(|part| part.0 = ms(150));
    let model = answers(vec![Ok(check(vec![type_text(LETTER)]))]).writing(parts);
    let world = world(model).showing(form(search())).start();
    let turn = world.submit("Write it");
    until(|| world.desktop.typed().len() >= 12).await;
    world.screen.change(|now| set_focus(now, field("City", 300.0, 100.0)));
    let result = turn.await.unwrap();
    let typed = world.desktop.typed();
    assert!(typed.len() < LETTER.len() && LETTER.starts_with(&typed), "{typed}");
    assert!(result.outcomes[0].detail.starts_with("Only the first "), "{:?}", result.outcomes);
}

#[tokio::test(start_paused = true)]
async fn an_answer_whose_first_action_is_not_understood_is_reported_to_the_model_once() {
    let cut = || Ok(ModelDecision { is_cut: true, ..check(vec![]) });
    let model = answers(vec![cut(), Ok(done(vec![click(540.0, 112.0)]))]);
    let (once, result) = world(model).showing(form(None)).run("Do it").await;
    assert_eq!((result.end, once.desktop.kinds()), (TurnEnd::Succeeded, vec![Kind::Click]));
    let told = once.model.contexts.lock().unwrap()[1].previous_outcomes[0].detail.clone();
    assert!(told.contains("could not be understood"), "{told}");
    let (world, result) = world(answers(vec![cut(), cut()])).showing(form(None)).run("Do it").await;
    assert_eq!((result.end, world.desktop.kinds().len(), world.model.calls()), (TurnEnd::Failed, 0, 2));
}
