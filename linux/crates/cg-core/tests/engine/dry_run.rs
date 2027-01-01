//! What replaying a routine without the model would have done, compared with what the model did.

use crate::support::*;
use cg_core::controls::Page;
use cg_core::desktop_control::{DesktopControl, WindowChange};
use cg_core::engine::TurnEnd;
use cg_core::memory::{Compared, Verdict};
use cg_core::models::{DesktopAction, DesktopActionKind as Kind, Field, Ground, ModelDecision, ScreenFrame};
use cg_core::ports::Installed;
use cg_core::routines::{Does, Recorded, Routine, Step, Why};
use std::sync::Arc;

const KWRITE: &str = "org.kde.kwrite";

fn recorded(kind: Kind, does: Does) -> Recorded {
    Recorded { kind, app: KWRITE.into(), does, shown: None }
}

fn clicked(role: &str, label: &str, is_on: Option<bool>) -> Recorded {
    recorded(Kind::Click, Does::Control { role: role.into(), label: label.into(), is_on, held: Vec::new() })
}

fn button(label: &str) -> Recorded {
    clicked("push button", label, None)
}

fn typed(text: &str) -> Recorded {
    recorded(Kind::TypeText, Does::Text(text.into()))
}

fn pressed(keys: &str) -> Recorded {
    recorded(Kind::PressKey, Does::Keys(keys.into()))
}

/// Does each action in a round of its own.
fn one_by_one(mut actions: Vec<DesktopAction>) -> Vec<ModelDecision> {
    let last = actions.pop();
    let rounds = actions.into_iter().map(|action| check(vec![action]));
    rounds.chain([done(last.into_iter().collect())]).collect()
}

async fn ran(setup: Setup, instruction: &str, recorded: Vec<Recorded>) -> (World, Vec<Compared>) {
    let world = setup.start();
    let step = Step { instruction: instruction.into(), recorded, ..Step::default() };
    Routine { name: "Report".into(), steps: vec![step] }.save(&world.memory).unwrap();
    assert_eq!(world.engine.submit("Report").await.end, TurnEnd::Succeeded);
    until(|| !world.memory.dry_runs().unwrap().is_empty()).await;
    let run = world.memory.dry_runs().unwrap().remove(0);
    assert_eq!(run.routine, "Report");
    (world, run.compared)
}

/// The verdicts on a step of `recorded` actions, in which the model did `actions` on `screen`.
async fn verdicts(screen: ScreenFrame, instruction: &str, recorded: Vec<Recorded>, actions: Vec<DesktopAction>) -> Vec<Verdict> {
    let setup = world(Model::script(one_by_one(actions))).showing(screen);
    ran(setup, instruction, recorded).await.1.into_iter().map(|compared| compared.verdict).collect()
}

fn different(model: &str) -> Verdict {
    Verdict::Different { model: model.into() }
}

fn left(rule: &str) -> Verdict {
    Verdict::Left { rule: rule.into() }
}

const PASSED: &str = "the model had already gone another way";
const LASTING: &str = "it can send, post, publish, delete, discard, pay or sign out";
const AFTER_TEXT: &str = "Enter or Space did not come right after a text in the same field";

fn grounded(screen: ScreenFrame, field: Option<Field>) -> ScreenFrame {
    ScreenFrame { ground: Some(Ground { window: "1".into(), popups: 0, lists: 0, field }), ..screen }
}

/// The buttons One, Two and Three below each other, at y = 110, 210 and 310.
fn buttons() -> ScreenFrame {
    let named = ["One", "Two", "Three"].iter().zip([100.0, 200.0, 300.0]);
    grounded(with_controls(named.map(|(label, y)| control("push button", label, 100.0, y)).collect()), None)
}

fn one() -> DesktopAction {
    click(120.0, 110.0)
}

fn two() -> DesktopAction {
    click(120.0, 210.0)
}

fn three() -> DesktopAction {
    click(120.0, 310.0)
}

#[tokio::test(start_paused = true)]
async fn the_same_actions_are_the_same_and_the_model_does_what_it_would_without_the_comparison() {
    let actions = || vec![one(), press("tab", &[]), three()];
    let (compared_world, compared) = ran(
        world(Model::script(one_by_one(actions()))).showing(buttons()),
        "Go",
        vec![button("One"), pressed("tab"), button("Three")],
    )
    .await;
    assert!(compared.iter().all(|compared| compared.verdict == Verdict::Same), "{compared:?}");
    assert_eq!(compared[0].replay, "click the push button “One”");
    assert_eq!(compared.iter().map(|compared| (compared.step, compared.action)).collect::<Vec<_>>(), [(1, 1), (1, 2), (1, 3)]);

    let plain = world(Model::script(one_by_one(actions()))).showing(buttons()).start();
    let step = Step { instruction: "Go".into(), ..Step::default() };
    Routine { name: "Report".into(), steps: vec![step] }.save(&plain.memory).unwrap();
    plain.engine.submit("Report").await;
    assert_eq!(plain.desktop.log(), compared_world.desktop.log());
    let told = |world: &World| {
        world.model.contexts.lock().unwrap().iter().map(|context| context.memory_context.clone()).collect::<Vec<_>>()
    };
    assert_eq!(told(&plain), told(&compared_world));
    assert!(plain.memory.dry_runs().unwrap().is_empty(), "nothing was recorded");
}

#[tokio::test(start_paused = true)]
async fn a_step_that_ran_without_the_model_is_not_compared() {
    let world = world(Model::script(vec![done(vec![one()])]))
        .installed(|name| Installed::One(name.into()))
        .showing(buttons())
        .on_action(|action, screen| {
            if action.kind.opens() {
                screen.frontmost_app = "Notes".into();
            }
        })
        .start();
    let open = recorded(Kind::OpenApp, Does::Open("Notes".into()));
    let steps = [("open Notes", open), ("Go", button("One"))].map(|(instruction, recorded)| Step {
        instruction: instruction.into(),
        recorded: vec![recorded],
        ..Step::default()
    });
    Routine { name: "Report".into(), steps: steps.into() }.save(&world.memory).unwrap();
    assert_eq!(world.engine.submit("Report").await.end, TurnEnd::Succeeded);
    until(|| !world.memory.dry_runs().unwrap().is_empty()).await;
    let run = world.memory.dry_runs().unwrap().remove(0);
    assert_eq!(world.model.calls(), 1, "the model was not asked to open Notes");
    let compared: Vec<_> = run.compared.iter().map(|compared| (compared.step, &compared.verdict)).collect();
    assert_eq!(compared, [(2, &Verdict::Same)]);
}

#[tokio::test(start_paused = true)]
async fn what_the_model_did_instead_is_told_by_name() {
    let steps = || vec![button("One"), button("Three")];
    let two_instead = different("click the push button “Two”");
    // Something else instead, something else before, and something left out.
    for (actions, expected) in [
        (vec![two(), three()], vec![two_instead.clone(), Verdict::Same]),
        (vec![two(), one(), three()], vec![two_instead.clone(), Verdict::Same]),
        (vec![three()], vec![different("click the push button “Three”"), Verdict::Same]),
        (vec![one()], vec![Verdict::Same, different("nothing more in this step")]),
        (vec![], vec![different("nothing more in this step"), left(PASSED)]),
        (vec![two(), press("escape", &[])], vec![two_instead, different("press escape")]),
        // The pointer alone changes nothing.
        (vec![DesktopAction { kind: Kind::Move, ..two() }, one(), three()], vec![Verdict::Same, Verdict::Same]),
    ] {
        assert_eq!(verdicts(buttons(), "Go", steps(), actions.clone()).await, expected, "{actions:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn what_the_model_did_after_the_last_recorded_action_is_told_once() {
    let more = || Verdict::More { model: "click the push button “Two”".into() };
    for (recorded, actions, expected) in [
        (button("One"), vec![one(), two(), three()], vec![Verdict::Same, more()]),
        (button("One"), vec![one(), DesktopAction { kind: Kind::Move, ..two() }], vec![Verdict::Same]),
        // The model does the rest of this step anyway.
        (pressed("return"), vec![press("Enter", &[]), two()], vec![left(AFTER_TEXT)]),
    ] {
        assert_eq!(verdicts(buttons(), "Go", vec![recorded], actions.clone()).await, expected, "{actions:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_click_needs_the_one_control_in_a_window_that_was_read_completely() {
    let other = ScreenFrame { frontmost_app_id: "org.kde.kate".into(), ..buttons() };
    let change = |change: fn(&mut cg_core::controls::Controls)| {
        let mut screen = buttons();
        change(Arc::make_mut(screen.controls.as_mut().unwrap()));
        screen
    };
    let twice = change(|all| all.named[1].label = "One".into());
    let similar = change(|all| all.named[1] = control("link", "One…", 100.0, 200.0));
    let covered = change(|all| all.named[0].is_reachable = false);
    let page = change(|all| all.page = Some(Page::default()));
    let gone = change(|all| all.named[0].label = "First".into());
    let unread = "the window could not be read completely";
    let several = "several controls could be meant";
    for (screen, expected) in [
        (other, left("another app was in front")),
        (partly_read(buttons(), 1), left(unread)),
        (page, left(unread)),
        (ScreenFrame { controls: None, ..buttons() }, left(unread)),
        (twice, left(several)),
        (similar, left(several)),
        (covered, left("a click would not reach the control")),
        (gone, Verdict::NotFound),
    ] {
        assert_eq!(verdicts(screen, "Go", vec![button("One")], vec![three()]).await, [expected]);
    }
}

#[tokio::test(start_paused = true)]
async fn a_link_or_list_item_has_to_be_named_in_the_step() {
    for role in ["link", "list item"] {
        let emails = vec![control(role, "Lunch on Friday", 100.0, 100.0), control(role, "Old invoice", 100.0, 200.0)];
        let screen = grounded(with_controls(emails), None);
        let old = || vec![clicked(role, "Old invoice", None), pressed("tab")];
        let actions = || vec![one(), press("tab", &[])];
        let rule = left("the step does not name this link or list item");
        let newest = verdicts(screen.clone(), "Open the newest email", old(), actions()).await;
        assert_eq!(newest, [rule, Verdict::Same], "the model opened another one, and that is this step");
        // The other one is content of the screen, which the user did not name.
        let named = verdicts(screen, "Open the old invoice", old(), actions()).await;
        assert_eq!(named, [different("click (not named in the step)"), Verdict::Same]);
    }
}

#[tokio::test(start_paused = true)]
async fn a_switch_that_is_right_already_is_left_alone() {
    let options = |is_on| {
        let mut wrap = control("check box", "Wrap lines", 100.0, 100.0);
        wrap.is_on = is_on;
        grounded(with_controls(vec![wrap, control("push button", "Two", 100.0, 200.0)]), None)
    };
    let steps = || vec![clicked("check box", "Wrap lines", Some(true)), button("Two")];
    let turned = || different("click the check box “Wrap lines”");
    for (is_on, actions, expected) in [
        (Some(true), vec![two()], vec![Verdict::Same, Verdict::Same]),
        (Some(false), vec![one(), two()], vec![Verdict::Same, Verdict::Same]),
        (Some(false), vec![two()], vec![different("click the push button “Two”"), Verdict::Same]),
        // The model turned off what was on, at once or later.
        (Some(true), vec![one(), two()], vec![turned(), Verdict::Same]),
        (Some(true), vec![two(), one()], vec![turned(), Verdict::Same]),
        (None, vec![one(), two()], vec![left("it was not clear whether the switch was on"), Verdict::Same]),
    ] {
        assert_eq!(verdicts(options(is_on), "Go", steps(), actions.clone()).await, expected, "{is_on:?} {actions:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn enter_needs_a_text_right_before_it_in_the_same_field() {
    let search = || form(field("search", 100.0, 100.0));
    let enter = || press("Enter", &[]);
    let text = || type_text("lofi");
    let steps = || vec![typed("lofi"), pressed("return")];
    let same = [Verdict::Same, Verdict::Same];
    assert_eq!(verdicts(search(), "Find lofi", steps(), vec![text(), enter()]).await, same);
    assert_eq!(verdicts(search(), "Find lofi", vec![pressed("return")], vec![enter()]).await, [left(AFTER_TEXT)]);
    // The field is called Search, and the message goes to somebody.
    assert_eq!(verdicts(search(), "Tell Anna lofi", steps(), vec![text(), enter()]).await, [Verdict::Same, left(LASTING)]);
    let sent =
        verdicts(search(), "Find lofi", vec![typed("lofi"), pressed("ctrl+return")], vec![text(), press("Enter", &["ctrl"])]);
    assert_eq!(sent.await[1], left(LASTING));

    // Another field has the keyboard after the text.
    let model = Model::script(one_by_one(vec![text(), enter()]));
    let setup = world(model).showing(search()).on_action(|action, screen| {
        if action.kind == Kind::TypeText {
            screen.ground.as_mut().unwrap().field = field("city", 300.0, 100.0);
        }
    });
    let compared = ran(setup, "Find lofi", steps()).await.1;
    assert_eq!(compared[1].verdict, left(AFTER_TEXT));
}

#[tokio::test(start_paused = true)]
async fn what_reaches_others_or_is_gone_for_good_goes_to_the_model() {
    for label in [
        "Send",
        "Move to Trash",
        "Don’t Save",
        "Post",
        "Log out",
        "Pay now",
        "Eliminar",
        "Enviarlo",
        "Cerrar sesión",
        "No guardar",
    ] {
        let screen = grounded(with_controls(vec![control("push button", label, 100.0, 100.0)]), None);
        assert_eq!(verdicts(screen, "Go", vec![button(label)], vec![one()]).await, [left(LASTING)], "{label}");
    }
    // It answers a question on the screen, or one that the step tells of.
    let question = |text| {
        grounded(with_controls(vec![control("push button", "OK", 100.0, 100.0), control("label", text, 100.0, 200.0)]), None)
    };
    let ok = || (vec![button("OK")], vec![one()]);
    for (text, instruction, expected) in [
        ("Delete 3 files?", "Go", left(LASTING)),
        ("Really?", "Borra los archivos", left(LASTING)),
        ("Saved", "Go", Verdict::Same),
    ] {
        let (steps, actions) = ok();
        assert_eq!(verdicts(question(text), instruction, steps, actions).await, [expected], "{text}");
    }
    // Without a field a key can be a shortcut, such as # for the trash in Gmail.
    let no_field = left("no text field had the keyboard, so the key could be a shortcut");
    for key in ["delete", "#"] {
        assert_eq!(verdicts(buttons(), "Go", vec![pressed(key)], vec![press(key, &[])]).await, std::slice::from_ref(&no_field));
    }
    let close = recorded(Kind::Control, Does::Desktop(DesktopControl::Window(WindowChange::Close)));
    let guarded = left("Skyplane asks before it, or never does it");
    assert_eq!(verdicts(buttons(), "Go", vec![close], vec![one()]).await, [guarded]);
}

#[tokio::test(start_paused = true)]
async fn the_log_holds_no_text_and_no_title() {
    let mut tab = control("page tab", "Letter to Anna", 100.0, 300.0);
    tab.is_on = Some(false);
    let mut screen = form(field("search", 100.0, 100.0));
    screen.window_title = "Letter to Anna — KWrite".into();
    Arc::make_mut(screen.controls.as_mut().unwrap()).named.push(tab);
    let steps = vec![
        typed("lofi beats"),
        recorded(Kind::OpenApp, Does::Open("https://example.com/find?q=lofi".into())),
        recorded(Kind::TypeText, Does::NotRepeatable(Why::NotSaid)),
        pressed("tab"),
    ];
    let actions = vec![type_text("dear diary"), three(), open_app("https://me@example.com/find?q=diary"), press("x", &[])];
    let instruction = "Look for lofi beats at https://example.com/find?q=lofi";
    let (_, compared) = ran(world(Model::script(one_by_one(actions))).showing(screen), instruction, steps).await;
    let log = format!("{compared:?}");
    for private in ["lofi", "diary", "Anna", "q=", "me@", "press x"] {
        assert!(!log.contains(private), "{private} is in {log}");
    }
    assert_eq!((compared[0].replay.as_str(), compared[1].replay.as_str()), ("type a text", "open example.com"));
}

#[tokio::test(start_paused = true)]
async fn only_what_was_due_is_told_of_a_run_that_stopped() {
    let model = Model::script(vec![check(vec![two()]), say("It is not there.", ModelDecision::default())]);
    let world = world(model).showing(buttons()).start();
    let step = |recorded| Step { instruction: "Go".into(), recorded, ..Step::default() };
    let steps = vec![step(vec![button("One"), button("Three")]), step(vec![button("Two")])];
    Routine { name: "Report".into(), steps }.save(&world.memory).unwrap();
    assert_eq!(world.engine.submit("Report").await.end, TurnEnd::Failed);
    until(|| !world.memory.dry_runs().unwrap().is_empty()).await;
    let compared = world.memory.dry_runs().unwrap().remove(0).compared;
    assert_eq!(compared.len(), 1, "{compared:?}");
    assert_eq!(compared[0].verdict, different("click the push button “Two”"));
}
