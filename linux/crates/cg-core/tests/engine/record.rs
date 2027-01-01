//! What a turn tells about its actions, for a routine that is being taught.

use crate::support::*;
use cg_core::desktop_control::{DesktopControl, WindowChange};
use cg_core::engine::TurnResult;
use cg_core::key_chord::Modifier;
use cg_core::models::{ActionOutcome, DesktopAction, DesktopActionKind as Kind, Field, Ground, ScreenFrame};
use cg_core::ports::DecisionChunk;
use cg_core::routines::{Change, Does, Recorded, Shown, Why};
use std::sync::Arc;

const KWRITE: &str = "org.kde.kwrite";

fn told(result: &TurnResult, instruction: &str) -> Vec<Recorded> {
    result.deeds.iter().map(|deed| deed.told(instruction)).collect()
}

fn does(result: &TurnResult, instruction: &str) -> Vec<Does> {
    told(result, instruction).into_iter().map(|action| action.does).collect()
}

fn control_of(role: &str, label: &str, is_on: Option<bool>) -> Does {
    Does::Control { role: role.into(), label: label.into(), is_on, held: Vec::new() }
}

/// Does each action in a round of its own.
fn one_by_one(actions: Vec<DesktopAction>) -> Model {
    let last = actions.len() - 1;
    let round = |(index, action)| if index == last { done(vec![action]) } else { check(vec![action]) };
    Model::script(actions.into_iter().enumerate().map(round).collect())
}

/// A dialog with a switch and two buttons that are called the same.
fn options() -> ScreenFrame {
    let mut wrap = control("check box", "Wrap lines", 100.0, 100.0);
    wrap.is_on = Some(false);
    let named = vec![
        wrap,
        control("push button", "More", 100.0, 200.0),
        control("push button", "Delete", 100.0, 300.0),
        control("push button", "Delete", 100.0, 400.0),
        control("page tab", "Letter to Anna", 100.0, 500.0),
    ];
    let ground = Some(Ground { window: "1".into(), popups: 0, lists: 0, field: None });
    ScreenFrame { ground, ..with_controls(named) }
}

fn turn_switch(screen: &mut ScreenFrame) {
    let mut controls = screen.controls.as_deref().unwrap().clone();
    controls.named[0].is_on = controls.named[0].is_on.map(|is_on| !is_on);
    screen.controls = Some(Arc::new(controls));
}

#[tokio::test(start_paused = true)]
async fn each_action_is_told_with_what_it_hit_and_what_showed_that_it_worked() {
    let model = one_by_one(vec![
        click(120.0, 110.0),
        click(120.0, 210.0),
        press("Esc", &[]),
        press("S", &["shift", Modifier::MAIN_NAME]),
        open_app("Notes"),
    ]);
    let setup = world(model).showing(options()).on_action(|action, screen| {
        let popups = &mut screen.ground.as_mut().unwrap().popups;
        match (action.kind, action.y) {
            (Kind::Click, Some(110.0)) => turn_switch(screen),
            (Kind::Click, _) => *popups = 1,
            (Kind::PressKey, _) if action.modifiers.is_empty() => *popups = 0,
            (Kind::PressKey, _) => screen.ground.as_mut().unwrap().window = "2".into(),
            _ => screen.frontmost_app_id = "org.gnome.Notes".into(),
        }
    });
    let (_, result) = setup.run("Prepare it").await;
    let shows = |app: &str, change| Some(Shown { app: app.into(), change });
    let action = |kind, does, shown| Recorded { kind, app: KWRITE.into(), does, shown };
    let save_as = Does::Keys(if cfg!(target_os = "macos") { "shift+meta+s" } else { "ctrl+shift+s" }.into());
    let expected = [
        action(Kind::Click, control_of("check box", "Wrap lines", Some(true)), shows(KWRITE, Some(Change::Nothing))),
        action(Kind::Click, control_of("push button", "More", None), shows(KWRITE, Some(Change::Opened))),
        action(Kind::PressKey, Does::Keys("escape".into()), shows(KWRITE, Some(Change::Closed))),
        action(Kind::PressKey, save_as, shows(KWRITE, Some(Change::OtherWindow))),
        action(Kind::OpenApp, Does::Open("Notes".into()), shows("org.gnome.Notes", None)),
    ];
    assert_eq!(told(&result, "Prepare it"), expected);
}

#[tokio::test(start_paused = true)]
async fn what_the_desktop_is_asked_for_is_told() {
    let model = Model::answering(|_| panic!("the model was asked"));
    let (_, result) = world(model).can(|_| true).run("maximize this window").await;
    assert_eq!(does(&result, "maximize this window"), [Does::Desktop(DesktopControl::Window(WindowChange::Maximize))]);
}

#[tokio::test(start_paused = true)]
async fn what_cannot_be_described_says_why() {
    let drag = DesktopAction { to_x: Some(300.0), to_y: Some(300.0), ..DesktopAction { kind: Kind::Drag, ..click(5.0, 5.0) } };
    for (action, why) in [
        (click(900.0, 700.0), Why::NothingNamed),
        (click(120.0, 310.0), Why::SeveralAlike),
        // Its label is the title of the window that it brings up.
        (click(120.0, 510.0), Why::Private),
        // It is still off.
        (click(120.0, 110.0), Why::SwitchUnclear),
        (scroll(), Why::NoFixedWay),
        (drag, Why::NoFixedWay),
        (type_text("Dear Anna"), Why::NotSaid),
        (type_text("etter"), Why::NotSaid),
        (press("7", &[]), Why::NotSaid),
        (open_app("https://docs.example.com/d/1234"), Why::NotSaid),
    ] {
        let setup = world(one_by_one(vec![action.clone()])).showing(options());
        let setup = setup.on_action(|action, screen| {
            if action.y == Some(510.0) {
                screen.window_title = "Letter to Anna — KWrite".into();
            }
        });
        let (_, result) = setup.run("Finish my letter").await;
        assert_eq!(does(&result, "Finish my letter"), [Does::NotRepeatable(why)], "{action:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_switch_that_is_gone_afterwards_is_not_repeatable() {
    let setup = world(one_by_one(vec![click(120.0, 110.0)])).showing(options());
    let (_, result) = setup.on_action(|_, screen| screen.controls = None).run("Wrap").await;
    assert_eq!(does(&result, "Wrap"), [Does::NotRepeatable(Why::SwitchUnclear)]);
}

#[tokio::test(start_paused = true)]
async fn what_the_user_said_word_for_word_is_kept() {
    let actions = vec![type_text("Dear Anna"), press("n", &[]), open_app("https://example.com/a?b=c")];
    let (_, result) = world(one_by_one(actions)).showing(options()).run("Go").await;
    let said = "Write Dear Anna, press N and open https://example.com/a?b=c";
    let expected = [Does::Text("Dear Anna".into()), Does::Keys("n".into()), Does::Open("https://example.com/a?b=c".into())];
    assert_eq!(does(&result, said), expected);

    // Skyplane made this address of what the user said.
    let search = "search YouTube for lofi beats";
    let (searched, result) = world(Model::answering(|_| panic!("the model was asked"))).run(search).await;
    assert_eq!(does(&result, search), [Does::Open(searched.desktop.opened()[0].clone())]);
}

#[tokio::test(start_paused = true)]
async fn nothing_private_is_told() {
    let secret = control("push button", "sk-1234567890abcdefghijklmnop", 100.0, 100.0);
    let field = Field { text: Some("Dinner with Tom".into()), ..field("note", 300.0, 100.0).unwrap() };
    let mut screen = with_controls(vec![secret, control("entry", "Dinner with Tom", 300.0, 100.0)]);
    screen.window_title = "Diary of 3 May".into();
    screen.ground = Some(Ground { window: "1".into(), popups: 0, lists: 0, field: Some(field) });
    let actions = vec![click(123.0, 117.0), click(320.0, 110.0), type_text("I love her"), scroll()];
    let (_, result) = world(one_by_one(actions.clone())).showing(screen.clone()).run("Write my diary").await;
    let told = told(&result, "Write my diary");
    let hidden = Does::NotRepeatable(Why::Private);
    assert_eq!((told.len(), &told[0].does, &told[1].does), (4, &hidden, &hidden));
    let saved = serde_json::to_string(&told).unwrap();
    for private in ["sk-", "Dinner", "Diary", "love", "123", "117", "400"] {
        assert!(!saved.contains(private), "{private} is in {saved}");
    }

    // Any button can be a key of a code there.
    let keypad =
        ScreenFrame { window_title: "Enter PIN".into(), ..with_controls(vec![control("push button", "4", 100.0, 100.0)]) };
    let (_, result) = world(one_by_one(vec![click(120.0, 110.0)])).showing(keypad).run("Enter it").await;
    assert_eq!(does(&result, "Enter it"), [Does::NotRepeatable(Why::Private)]);
}

#[tokio::test(start_paused = true)]
async fn what_ran_while_the_model_was_writing_is_told_once() {
    let model = Model::script(vec![done(vec![click(120.0, 110.0), type_text("hello")])]).streaming().delay(ms(50));
    let (world, result) = world(model)
        .showing(form(None))
        .on_action(|action, screen| {
            if action.kind == Kind::Click {
                screen.ground.as_mut().unwrap().field = field("search", 100.0, 100.0);
            }
        })
        .run("Search for hello")
        .await;
    assert_eq!(world.desktop.kinds(), [Kind::Click, Kind::TypeText]);
    let told = told(&result, "Search for hello");
    assert_eq!(told[0].does, control_of("entry", "Search", None));
    assert_eq!((told.len(), &told[1].does), (2, &Does::Text("hello".into())));
    assert!(told.iter().all(|action| action.shown.is_some()));
}

#[tokio::test(start_paused = true)]
async fn a_text_that_went_to_the_field_itself_is_told_like_a_typed_one() {
    let select = press("a", &[Modifier::MAIN_NAME]);
    let written = vec![
        (ms(0), DecisionChunk::Action { action: select.clone(), index: 0 }),
        (ms(0), DecisionChunk::Action { action: type_text("Lisbon"), index: 1 }),
    ];
    let mut all = Vec::new();
    for (can_be_set, parts) in [(false, vec![]), (true, vec![]), (true, written)] {
        let model = Model::script(vec![check(vec![select.clone(), type_text("Lisbon")]), done(vec![])]).writing(parts);
        let field = field("City", 100.0, 100.0).map(|field| Field { text: Some("Porto".into()), can_be_set, ..field });
        let (world, result) = world(model).showing(form(field)).run("write Lisbon").await;
        assert_eq!(world.desktop.offered.lock().unwrap().len(), usize::from(can_be_set));
        all.push(does(&result, "write Lisbon"));
    }
    assert!(all[0].len() == 2 && all[1] == all[0] && all[2] == all[0], "{all:?}");
}

#[tokio::test(start_paused = true)]
async fn a_text_that_was_typed_in_two_parts_is_one_action() {
    let text = "a long text that is written piece by piece, so that most of it is there before its end is known";
    for is_finished in [true, false] {
        let answer = if is_finished { done(vec![type_text(text)]) } else { done(vec![press("escape", &[])]) };
        let beginning = DecisionChunk::Text { text: text[..70].into(), index: 0 };
        let model =
            Model::script(vec![answer, done(vec![press("escape", &[])])]).writing(vec![(ms(10), beginning)]).delay(ms(50));
        let screen = form(field("search", 100.0, 100.0));
        let instruction = format!("Type {text}");
        // Skyplane would type it without the model if it were asked just that.
        let (world, result) = world(model).showing(screen).run("Fill in the form").await;
        assert!(world.desktop.typed().starts_with(&text[..12]), "{}", world.desktop.typed());
        let first = if is_finished { Does::Text(text.into()) } else { Does::NotRepeatable(Why::CutOff) };
        assert_eq!(does(&result, &instruction)[0], first);
        assert_eq!(does(&result, &instruction).len(), if is_finished { 1 } else { 2 });
    }
}

#[tokio::test(start_paused = true)]
async fn an_action_that_may_have_happened_is_told_and_one_that_did_not_is_not() {
    for (is_safe, expected) in [(false, vec![Does::NotRepeatable(Why::CutOff)]), (true, vec![])] {
        let model = Model::script(vec![check(vec![click(120.0, 210.0)]), done(vec![])]);
        let setup = world(model).showing(options());
        let setup = setup
            .outcome(move |action| Ok(ActionOutcome { safe_to_replan: is_safe, ..ActionOutcome::failure(action, "No answer") }));
        let (_, result) = setup.run("Open it").await;
        assert_eq!(does(&result, "Open it"), expected);
    }
}

#[tokio::test(start_paused = true)]
async fn the_label_of_a_link_or_list_item_is_told_only_if_the_user_said_it() {
    let label = "Re: Dinner, Friday";
    for (role, is_content) in
        [("link", true), ("list item", true), ("push button", false), ("menu item", false), ("entry", false)]
    {
        let screen = with_controls(vec![control(role, label, 100.0, 100.0)]);
        let (_, result) = world(one_by_one(vec![click(120.0, 110.0)])).showing(screen).run("Go").await;
        let kept = control_of(role, label, None);
        assert_eq!(does(&result, "Open the one called re dinner friday"), std::slice::from_ref(&kept), "{role}");
        for unsaid in ["Open the newest one", "Open the one about dinner"] {
            let expected = if is_content { Does::NotRepeatable(Why::NotSaid) } else { kept.clone() };
            assert_eq!(does(&result, unsaid), [expected], "{role}");
        }
    }
    // Nothing in this label can be said.
    let screen = with_controls(vec![control("link", "★", 100.0, 100.0)]);
    let (_, result) = world(one_by_one(vec![click(120.0, 110.0)])).showing(screen).run("Go").await;
    assert_eq!(does(&result, "Open the star"), [Does::NotRepeatable(Why::NotSaid)]);
}
