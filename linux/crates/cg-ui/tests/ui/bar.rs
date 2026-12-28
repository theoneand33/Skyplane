use crate::fixtures;
use cg_core::assistant::{Activity, ActivityKind, Microphone, Order, Page, SharingState, View};
use cg_core::hotkey::Hotkey;
use cg_core::memory::{MemoryScope, Note};
use cg_ui::bar::{self, Bar, Part, Window};
use cg_ui::placement::Position;
use cg_ui::setup::{AgentStatus, NoteKind, SetupOrder, SetupView, Update, VoiceKind};
use rune::{Chord, ChordKey, ElementInfo, Env, Key, KeyEvent, LiveRegion, Mods, PhysicalInput, PhysicalKeyCode, Runtime};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc::{self, UnboundedReceiver};

mod stress;

const AREA: (f32, f32) = (1200.0, 800.0);

struct Screen {
    runtime: Runtime<Bar>,
    orders: UnboundedReceiver<Order>,
    setup_orders: UnboundedReceiver<SetupOrder>,
    window: Arc<Mutex<Vec<&'static str>>>,
}

struct Recorder {
    calls: Arc<Mutex<Vec<&'static str>>>,
    keeps_keys: bool,
}

impl Window for Recorder {
    fn take_keys(&self, take: bool) {
        self.calls.lock().unwrap().push(if take { "take keys" } else { "give keys back" });
    }

    fn show(&self) {
        self.calls.lock().unwrap().push("show");
    }

    fn hide(&self) {
        self.calls.lock().unwrap().push("hide");
    }

    fn keeps_keys(&self) -> bool {
        self.keeps_keys
    }

    fn renew(&self) {
        self.calls.lock().unwrap().push("renew");
    }

    fn resize(&self, _: (f32, f32)) {
        self.calls.lock().unwrap().push("resize");
    }
}

impl Screen {
    fn new(view: View, setup: SetupView) -> Self {
        let screen = Self::of(Part::Whole, false, view, setup);
        assert_eq!(screen.window.lock().unwrap().remove(0), "show");
        screen
    }

    fn of(part: Part, keeps_keys: bool, view: View, setup: SetupView) -> Self {
        let (orders, inbox) = mpsc::unbounded_channel();
        let (setup_orders, setup_inbox) = mpsc::unbounded_channel();
        let window = Arc::default();
        let mut bar = Bar::new(part, view, setup, orders, setup_orders);
        bar.attach(Recorder { calls: Arc::clone(&window), keeps_keys });
        let mut runtime = Runtime::new(bar, bar::view, AREA, Env { system_dark: true, scale: 1.0 });
        runtime.on_key = Some(Bar::key);
        let mut screen = Self { runtime, orders: inbox, setup_orders: setup_inbox, window };
        screen.settle();
        screen
    }

    fn settle(&mut self) {
        for _ in 0..90 {
            self.runtime.frame(1.0 / 60.0);
        }
    }

    fn show(&mut self, view: View) {
        self.runtime.update(|bar, tx| bar.show(view, tx));
        self.settle();
    }

    fn set_up(&mut self, setup: SetupView) {
        self.runtime.update(|bar, tx| bar.show_setup(setup, tx));
        self.settle();
    }

    /// What a screen reader says when `change` happens.
    fn hears(&mut self, change: impl FnOnce(&mut Bar, &mut rune::Tx)) -> Vec<(String, LiveRegion)> {
        let mut said = Vec::new();
        self.runtime.update(|bar, tx| {
            change(bar, tx);
            said = tx.requested().announcements().map(|(text, how)| (text.to_owned(), how)).collect();
        });
        self.settle();
        said
    }

    fn element(&self, key: &str) -> ElementInfo {
        let named = |element: &ElementInfo| element.key.as_deref() == Some(key) && !element.exiting;
        self.runtime.elements().into_iter().find(named).unwrap_or_else(|| panic!("no {key}"))
    }

    fn focused(&self) -> Option<String> {
        self.runtime.elements().into_iter().find(|element| element.focused).and_then(|element| element.key)
    }

    /// Whether all of `key` can be seen on the bar.
    fn is_in_sight(&self, key: &str) -> bool {
        let ([x, y, w, h], [left, top, width, height]) = (self.runtime.presented(key).expect(key).0, self.place());
        x >= left && y >= top && x + w <= left + width && y + h <= top + height
    }

    fn open_menu(&mut self) {
        let (x, y) = self.runtime.find("write").unwrap();
        self.runtime.secondary_down(x, y);
        self.runtime.secondary_up(x, y);
        self.settle();
    }

    fn has(&self, key: &str) -> bool {
        self.runtime.find(key).is_some()
    }

    fn is_minimal(&self) -> bool {
        self.has("talk-mark") && !self.has("write")
    }

    fn has_text(&self, text: &str) -> bool {
        self.runtime.elements().iter().any(|element| !element.exiting && element.text.as_deref() == Some(text))
    }

    /// The tooltip that appears when the pointer rests on `key`.
    fn help(&mut self, key: &str) -> String {
        let (x, y) = self.runtime.find(key).unwrap_or_else(|| panic!("no {key}"));
        self.runtime.pointer_move(x, y);
        self.settle();
        let (text, _) = self.runtime.help_tooltip().unwrap_or_else(|| panic!("no tooltip on {key}"));
        text.to_owned()
    }

    fn drag(&mut self, key: &str, by: (f32, f32)) {
        let (x, y) = self.runtime.find(key).unwrap_or_else(|| panic!("no {key}"));
        self.runtime.pointer_down(x, y);
        for step in 1..=10 {
            let share = step as f32 / 10.0;
            self.runtime.pointer_move(x + by.0 * share, y + by.1 * share);
            self.runtime.frame(1.0 / 60.0);
        }
        self.runtime.pointer_up(x + by.0, y + by.1);
        self.settle();
    }

    fn click(&mut self, key: &str) {
        self.drag(key, (0.0, 0.0));
    }

    fn press(&mut self, key: Key) {
        self.runtime.key(KeyEvent { key, mods: Default::default() });
        self.settle();
    }

    /// Presses a key as a keyboard does, with where it is and the modifiers that are down.
    fn press_all(&mut self, mods: Mods, key: PhysicalKeyCode, typed: Key) {
        self.runtime.physical_input(PhysicalInput::Modifiers(mods));
        self.runtime.physical_key_input(
            PhysicalInput::Key { key, mods, pressed: true, repeat: false, text: None, consumed_mods: Mods::NONE },
            KeyEvent { key: typed, mods },
            None,
        );
        self.runtime.physical_input(PhysicalInput::Key {
            key,
            mods,
            pressed: false,
            repeat: false,
            text: None,
            consumed_mods: Mods::NONE,
        });
        self.runtime.physical_input(PhysicalInput::Modifiers(Mods::NONE));
        self.settle();
    }

    /// Holds the keys that allow a confirmation, or goes on holding them.
    fn hold_allow(&mut self, repeat: bool) {
        // Rune reports Control as both where it is what shortcuts use.
        let mods = if cfg!(target_os = "macos") { Mods::CMD | Mods::LOGO } else { Mods::CMD | Mods::CTRL };
        let key = PhysicalKeyCode::Enter;
        self.runtime.physical_input(PhysicalInput::Modifiers(mods));
        self.runtime.physical_key_input(
            PhysicalInput::Key { key, mods, pressed: true, repeat, text: None, consumed_mods: Mods::NONE },
            KeyEvent { key: Key::Enter, mods },
            None,
        );
        self.runtime.frame(1.0 / 60.0);
        self.poll();
    }

    fn let_go(&mut self) {
        self.runtime.physical_input(PhysicalInput::Modifiers(Mods::NONE));
        self.runtime.frame(1.0 / 60.0);
        self.poll();
    }

    /// Gives the user time to see a confirmation.
    fn read(&mut self) {
        self.poll();
        self.settle();
        self.poll();
    }

    fn poll(&mut self) {
        self.runtime.update(|bar, tx| {
            bar.poll(tx.clock(), tx);
        });
    }

    fn write(&mut self, field: &str, text: &str) {
        self.click(field);
        text.chars().for_each(|c| {
            self.runtime.key(KeyEvent { key: Key::Text(c.to_string()), mods: Default::default() });
        });
        self.settle();
    }

    /// The only order since the last call.
    fn order(&mut self) -> Order {
        let order = self.orders.try_recv().expect("an order");
        assert!(self.orders.try_recv().is_err(), "more than one order");
        order
    }

    fn setup_order(&mut self) -> SetupOrder {
        self.setup_orders.try_recv().expect("a setup order")
    }

    fn place(&self) -> [f32; 4] {
        self.runtime.presented("bar").expect("the bar").0
    }
}

fn resting() -> Screen {
    Screen::new(View::default(), fixtures::setup())
}

#[test]
fn the_resting_bar_talks_or_opens_the_text_field() {
    let mut screen = resting();
    screen.click("talk");
    assert!(matches!(screen.order(), Order::ToggleVoice));
    screen.click("talk-mark");
    assert!(matches!(screen.order(), Order::ToggleVoice));
    screen.click("write");
    assert!(matches!(screen.order(), Order::Open(Page::Composer)));
}

fn minimal(position: Position) -> Screen {
    Screen::new(View::default(), SetupView { minimal: true, position, ..fixtures::setup() })
}

#[test]
fn the_minimal_bar_is_its_mark_until_the_pointer_is_over_it() {
    let presets = [Position::BottomLeft, Position::BottomCenter, Position::BottomRight, Position::TopCenter];
    for position in presets {
        let usual = Screen::new(View::default(), SetupView { position, ..fixtures::setup() }).place();
        let mut screen = minimal(position);
        let [x, y, w, h] = screen.place();
        assert_eq!((w, h), (40.0, 40.0));
        assert!(x >= usual[0] && x + w <= usual[0] + usual[2] && y == usual[1], "within the usual bar");
        assert!(screen.is_minimal());

        screen.runtime.pointer_move(x + w / 2.0, y + h / 2.0);
        screen.settle();
        assert_eq!(screen.place(), usual, "{position:?}");
        screen.click("write");
        assert!(matches!(screen.order(), Order::Open(Page::Composer)));

        screen.runtime.pointer_move(600.0, 400.0);
        screen.settle();
        assert_eq!(screen.place(), [x, y, w, h], "{position:?}");
    }
    assert_eq!(minimal(Position::BottomLeft).place()[0], 10.0, "it is at the side");
    assert_eq!(minimal(Position::BottomRight).place()[0], AREA.0 - 50.0);
}

#[test]
fn the_minimal_bar_can_be_pressed_without_hovering_first() {
    let mut screen = minimal(Position::BottomCenter);
    screen.click("talk-mark");
    assert!(matches!(screen.order(), Order::ToggleVoice));

    let mut screen = minimal(Position::BottomCenter);
    screen.press(Key::Tab);
    assert_eq!(screen.focused().as_deref(), Some("talk-mark"));
    screen.press(Key::Enter);
    assert!(matches!(screen.order(), Order::ToggleVoice));
}

#[test]
fn a_drag_keeps_the_minimal_bar_open_until_the_pointer_leaves() {
    let mut screen = minimal(Position::BottomCenter);
    let [x, y, w, h] = screen.place();
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    screen.runtime.pointer_move(x, y);
    screen.settle();
    screen.runtime.pointer_down(x, y);
    screen.runtime.pointer_move(x - 200.0, y - 300.0);
    screen.runtime.frame(1.0 / 60.0);
    assert!(screen.has("write"));
    screen.runtime.pointer_up(x - 200.0, y - 300.0);
    screen.settle();
    assert!(matches!(screen.setup_order(), SetupOrder::MoveBar(Position::Custom { .. })));
    assert!(screen.orders.try_recv().is_err(), "it is not a click");
    screen.runtime.pointer_move(5.0, 5.0);
    screen.settle();
    assert!(screen.is_minimal());
}

#[test]
fn a_drag_that_begins_on_the_mark_moves_the_bar_as_far_as_the_pointer() {
    let mut screen = minimal(Position::BottomCenter);
    let usual = resting().place();
    let (x, y) = screen.runtime.find("talk-mark").unwrap();
    screen.runtime.pointer_down(x, y);
    screen.runtime.frame(1.0 / 60.0);
    assert!(screen.is_minimal(), "a press alone does not open it");
    screen.runtime.pointer_move(x - 200.0, y - 300.0);
    screen.runtime.frame(1.0 / 60.0);
    let place = screen.runtime.state.place().1.unwrap();
    assert_eq!((place.x, place.y, place.w), (usual[0] - 200.0, usual[1] - 300.0, usual[2]));
    screen.runtime.pointer_up(x - 200.0, y - 300.0);
    screen.settle();
    assert!(matches!(screen.setup_order(), SetupOrder::MoveBar(Position::Custom { .. })));
    assert!(screen.orders.try_recv().is_err(), "it is not a click");
}

#[test]
fn the_minimal_bar_still_shows_what_goes_on() {
    let mut screen = minimal(Position::BottomCenter);
    for (view, key) in
        [(fixtures::listening(), "stop"), (fixtures::confirming(), "allow"), (fixtures::on(Page::Composer), "collapse")]
    {
        screen.show(view);
        assert!(screen.is_in_sight(key));
        // Over what is open, but not over the resting bar.
        let [x, y, ..] = screen.place();
        screen.runtime.pointer_move(x + 20.0, y + 20.0);
        screen.settle();
        if key == "stop" {
            screen.runtime.pointer_move(20.0, 20.0);
        }
        screen.settle();
        screen.show(View::default());
        assert!(screen.is_minimal(), "after {key}");
    }
}

#[test]
fn the_menu_and_the_hide_button_work_in_minimal_mode() {
    let mut screen = minimal(Position::BottomCenter);
    let (x, y) = screen.runtime.find("talk-mark").unwrap();
    screen.runtime.pointer_move(x, y);
    screen.settle();
    screen.open_menu();
    screen.runtime.pointer_move(20.0, 20.0);
    screen.settle();
    assert!(screen.has("menu") && screen.has("write"), "it stays open with its menu");
    screen.press(Key::Escape);
    assert!(screen.is_minimal());

    screen.runtime.pointer_move(x, y);
    screen.settle();
    screen.click("hide");
    screen.runtime.update(Bar::reveal);
    assert_eq!(screen.runtime.state.place().1.unwrap().w, 40.0);
}

#[test]
fn minimal_mode_is_turned_on_in_the_settings() {
    let mut screen = Screen::new(fixtures::on(Page::General), fixtures::setup());
    let [x, y, w, h] = screen.runtime.presented("minimal-row").unwrap().0;
    screen.runtime.pointer_down(x + w - 10.0, y + h / 2.0);
    screen.runtime.pointer_up(x + w - 10.0, y + h / 2.0);
    screen.settle();
    assert!(matches!(screen.setup_order(), SetupOrder::UseMinimal(true)));
}

#[test]
fn a_drag_moves_the_bar_and_is_not_a_click() {
    let mut screen = resting();
    let before = screen.place();
    screen.drag("write", (-200.0, -300.0));
    assert!(screen.orders.try_recv().is_err());
    let SetupOrder::MoveBar(Position::Custom { .. }) = screen.setup_order() else { panic!("the bar has moved") };
    let after = screen.place();
    assert!((after[0] - before[0] + 200.0).abs() < 1.0 && (after[1] - before[1] + 300.0).abs() < 1.0, "{after:?}");
}

#[test]
fn a_drag_into_a_corner_takes_that_position() {
    let mut screen = resting();
    let left = screen.place()[0];
    screen.drag("write", (-left, -5.0));
    assert!(matches!(screen.setup_order(), SetupOrder::MoveBar(Position::BottomLeft)));
}

#[test]
fn the_bar_stays_on_the_screen_while_a_page_is_open() {
    let mut setup = fixtures::setup();
    setup.position = Position::BottomRight;
    let screen = Screen::new(fixtures::on(Page::Agent), setup);
    let [x, y, w, h] = screen.place();
    assert!(x >= 0.0 && y >= 0.0 && x + w <= AREA.0 && y + h <= AREA.1);
    assert!(w > 500.0);
}

#[test]
fn the_other_button_opens_a_menu() {
    let mut screen = resting();
    assert!(!screen.has("menu"));
    let (x, y) = screen.runtime.find("write").unwrap();
    screen.runtime.secondary_down(x, y);
    screen.runtime.secondary_up(x, y);
    screen.settle();
    screen.click("menu-hide");
    assert_eq!(*screen.window.lock().unwrap(), ["take keys", "give keys back", "hide"]);
    assert!(!screen.has("menu"));
    assert_eq!(screen.runtime.state.place(), (AREA, None));
}

#[test]
fn escape_closes_the_menu_and_gives_the_keys_back() {
    let mut screen = resting();
    let (x, y) = screen.runtime.find("write").unwrap();
    screen.runtime.secondary_down(x, y);
    screen.runtime.secondary_up(x, y);
    screen.settle();
    let handled = Arc::new(Mutex::new(Vec::new()));
    for _ in 0..2 {
        let seen = Arc::clone(&handled);
        let event = KeyEvent { key: Key::Escape, mods: Default::default() };
        screen.runtime.update(move |bar, tx| seen.lock().unwrap().push(bar.key(&event, tx)));
        screen.settle();
        assert!(!screen.has("menu"));
    }
    assert_eq!(*handled.lock().unwrap(), [true, false], "without a menu the key is not the bar's");
    assert_eq!(*screen.window.lock().unwrap(), ["take keys", "give keys back"]);
    assert!(matches!(screen.setup_order(), SetupOrder::ReturnFocus));
    assert!(screen.orders.try_recv().is_err());
}

#[test]
fn a_page_opened_from_the_menu_keeps_the_keys() {
    let mut screen = resting();
    let (x, y) = screen.runtime.find("write").unwrap();
    screen.runtime.secondary_down(x, y);
    screen.runtime.secondary_up(x, y);
    screen.settle();
    screen.click("menu-type");
    assert!(matches!(screen.order(), Order::Open(Page::Composer)));
    assert_eq!(*screen.window.lock().unwrap(), ["take keys"]);
    assert!(screen.setup_orders.try_recv().is_err(), "the focus stays");
}

#[test]
fn general_settings_fit_a_tall_screen_and_scroll_above_the_footer_on_a_short_one() {
    let mut screen = Screen::new(fixtures::on(Page::General), fixtures::setup());
    screen.runtime.update(|bar, _| bar.show_screens(vec!["eDP-1".into(), "DP-2".into()]));
    screen.settle();
    let updates_visible = |screen: &Screen| {
        let updates = screen.element("updates-row");
        updates.visible[3] >= updates.rect[3] - 1.0
    };
    assert!(updates_visible(&screen));

    screen.runtime.set_viewport((600.0, 320.0), 1.0);
    screen.settle();
    assert!(!updates_visible(&screen));
    let footer = screen.element("version").rect;
    let (x, y) = screen.runtime.find("general").unwrap();
    screen.runtime.wheel(x, y, -400.0);
    screen.settle();
    assert!(updates_visible(&screen));
    assert_eq!(screen.element("version").rect, footer);
}

#[test]
fn the_screen_can_be_chosen_when_there_are_several() {
    let mut screen = Screen::new(fixtures::on(Page::General), fixtures::setup());
    screen.runtime.update(|bar, _| bar.show_screens(vec!["eDP-1".into()]));
    screen.settle();
    assert!(!screen.has("screen-menu"));
    screen.runtime.update(|bar, _| bar.show_screens(vec!["eDP-1".into(), "DP-2".into()]));
    screen.settle();
    screen.click("screen-menu");
    for key in [Key::Down, Key::Down, Key::Down, Key::Enter] {
        screen.press(key);
    }
    let SetupOrder::UseScreen(Some(name)) = screen.setup_order() else { panic!("a screen") };
    assert_eq!(name, "DP-2");
}

#[test]
fn a_click_beside_the_menu_closes_it() {
    let mut screen = resting();
    let (x, y) = screen.runtime.find("write").unwrap();
    screen.runtime.secondary_down(x, y);
    screen.runtime.secondary_up(x, y);
    screen.settle();
    assert!(screen.has("menu"));
    screen.runtime.pointer_down(20.0, 20.0);
    screen.runtime.pointer_up(20.0, 20.0);
    screen.settle();
    assert!(!screen.has("menu") && screen.has("write"));
}

#[test]
fn a_hidden_bar_comes_back_when_there_is_something_to_show() {
    let mut screen = Screen::new(fixtures::listening(), fixtures::setup());
    let (x, y) = screen.runtime.find("session").unwrap();
    screen.runtime.secondary_down(x, y);
    screen.runtime.secondary_up(x, y);
    screen.settle();
    screen.click("menu-hide");
    assert!(matches!(screen.order(), Order::Stop), "nothing goes on out of sight");
    screen.show(fixtures::listening());
    screen.runtime.state.restore();
    screen.show(View::default());
    assert_eq!(*screen.window.lock().unwrap(), ["take keys", "give keys back", "hide"]);
    screen.show(fixtures::replying());
    assert_eq!(*screen.window.lock().unwrap(), ["take keys", "give keys back", "hide", "show"]);
    assert!(screen.runtime.state.place().1.is_some());
}

#[test]
fn keys_go_to_the_bar_only_while_a_page_is_open() {
    let mut screen = resting();
    screen.show(fixtures::on(Page::Composer));
    assert_eq!(*screen.window.lock().unwrap(), ["show", "take keys"]);
    screen.show(fixtures::on(Page::Agent));
    assert_eq!(screen.window.lock().unwrap().len(), 2);
    screen.show(View::default());
    assert_eq!(*screen.window.lock().unwrap(), ["show", "take keys", "give keys back"]);
    assert!(matches!(screen.setup_order(), SetupOrder::ReturnFocus));
}

#[test]
fn the_text_field_is_ready_to_type_in_and_sends_on_return() {
    let mut screen = resting();
    screen.show(fixtures::on(Page::Composer));
    "Hi".chars().for_each(|c| screen.press(Key::Text(c.to_string())));
    screen.press(Key::Enter);
    assert!(matches!(screen.order(), Order::Submit(text) if text == "Hi"));
    assert!(!screen.has("send"), "the field is empty again");
}

#[test]
fn the_field_grows_with_its_text() {
    let mut screen = Screen::new(fixtures::on(Page::Composer), fixtures::setup());
    let before = screen.place()[3];
    screen.write("draft", &"a long instruction ".repeat(12));
    let after = screen.place()[3];
    assert!(after > before + 20.0, "{before} -> {after}");
}

#[test]
fn a_failed_instruction_comes_back_unless_there_is_a_new_one() {
    let mut screen = Screen::new(fixtures::on(Page::Composer), fixtures::setup());
    screen.runtime.update(|bar, _| bar.draft("first".into()));
    screen.runtime.update(|bar, _| bar.draft("second".into()));
    screen.settle();
    screen.click("send");
    assert!(matches!(screen.order(), Order::Submit(text) if text == "first"));
}

#[test]
fn what_was_heard_is_added_to_the_text_field_and_sent_by_the_user() {
    let mut screen = Screen::new(fixtures::on(Page::Composer), fixtures::setup());
    screen.runtime.update(|bar, _| bar.heard("Open the draft"));
    screen.runtime.update(|bar, _| bar.heard("and print it"));
    screen.settle();
    screen.click("send");
    assert!(matches!(screen.order(), Order::Submit(text) if text == "Open the draft and print it"));
}

#[test]
fn looking_over_what_was_heard_is_turned_on_in_the_settings() {
    let mut screen = Screen::new(fixtures::on(Page::Access), fixtures::setup());
    let [x, y, w, h] = screen.runtime.presented("review-row").unwrap().0;
    screen.runtime.pointer_down(x + w - 10.0, y + h / 2.0);
    screen.runtime.pointer_up(x + w - 10.0, y + h / 2.0);
    screen.settle();
    assert!(matches!(screen.order(), Order::ReviewSpeech(true)));
}

#[test]
fn an_instruction_that_ran_after_all_leaves_the_field_unless_it_was_changed() {
    let mut screen = Screen::new(fixtures::on(Page::Composer), fixtures::setup());
    screen.runtime.update(|bar, _| bar.draft("first".into()));
    screen.runtime.update(|bar, _| bar.sent("other"));
    screen.runtime.update(|bar, _| bar.draft("second".into()));
    screen.runtime.update(|bar, _| bar.sent("first"));
    screen.runtime.update(|bar, _| bar.draft("third".into()));
    screen.settle();
    screen.click("send");
    assert!(matches!(screen.order(), Order::Submit(text) if text == "third"));
}

#[test]
fn a_deleted_note_with_a_long_name_can_be_restored() {
    let mut setup = fixtures::setup();
    let mut note = setup.notes.remove(0);
    note.key = "a long name ".repeat(20);
    setup.forgotten = vec![note];
    let mut screen = Screen::new(fixtures::on(Page::Memory), setup);
    let [x, _, w, _] = screen.place();
    let [left, _, width, _] = screen.element("undo").rect;
    assert!(left > x && left + width < x + w, "{left} {width}");
    screen.click("undo");
    assert!(matches!(screen.setup_order(), SetupOrder::RestoreNotes));
}

#[test]
fn sharing_sends_the_instruction_that_waits() {
    let mut screen = Screen::new(fixtures::asking_for_the_screen(Some(Page::Composer)), fixtures::setup());
    screen.click("share");
    assert!(matches!(screen.order(), Order::ShareScreen(None)));
}

#[test]
fn sharing_leaves_what_the_user_was_writing_when_something_else_came_to_wait() {
    // A pinned instruction comes back to the text field, "Continue" does not.
    for (request, comes_back) in [("What does this chart show?", true), ("Continue", false)] {
        let mut screen = Screen::new(fixtures::on(Page::Composer), fixtures::setup());
        screen.write("draft", "Email Sam about");
        if comes_back {
            screen.runtime.update(|bar, _| bar.draft(request.into()));
        }
        let view = fixtures::asking_for_the_screen(Some(Page::Composer));
        screen.show(View { request: Some(request.into()), ..view });
        screen.click("share");
        assert!(matches!(screen.order(), Order::ShareScreen(None)), "{request}");
        assert!(screen.has_text("Email Sam about"), "{request}");
    }
}

#[test]
fn sharing_sends_what_the_user_made_of_the_instruction_that_waits() {
    let request = "What does this chart show?";
    // The view and the text come independently of each other.
    for text_first in [true, false] {
        let mut screen = Screen::new(fixtures::on(Page::Composer), fixtures::setup());
        if text_first {
            screen.runtime.update(|bar, _| bar.draft(request.into()));
        }
        screen.show(fixtures::asking_for_the_screen(Some(Page::Composer)));
        if !text_first {
            screen.runtime.update(|bar, _| bar.draft(request.into()));
        }
        screen.settle();
        screen.write("draft", "x");
        screen.click("share");
        assert!(matches!(screen.order(), Order::ShareScreen(Some(text)) if text != request), "{text_first}");
    }
}

#[test]
fn what_is_written_after_going_on_replaces_it() {
    let mut screen = Screen::new(fixtures::on(Page::Composer), fixtures::setup());
    screen.write("draft", "Open the draft");
    let view = fixtures::asking_for_the_screen(Some(Page::Composer));
    screen.show(View { request: Some("Continue".into()), ..view });
    // What it goes on with leaves the text field, here after the view has come.
    screen.runtime.update(|bar, _| bar.sent("Open the draft"));
    screen.settle();
    screen.write("draft", "Email Sam");
    screen.click("share");
    assert!(matches!(screen.order(), Order::ShareScreen(Some(text)) if text == "Email Sam"));
}

#[test]
fn an_open_page_says_what_went_wrong() {
    let refused = Activity { kind: ActivityKind::Problem, text: "Skyplane was not allowed to see the screen.".into() };
    for page in [Page::Composer, Page::Access] {
        let view = fixtures::asking_for_the_screen(Some(page));
        let mut screen = Screen::new(view.clone(), fixtures::setup());
        assert!(!screen.has("problem"));
        let failed = View { activity: vec![refused.clone()], ..view.clone() };
        screen.show(failed.clone());
        assert!(screen.has("problem"), "{page:?}");
        screen.show(View { request: None, ..failed.clone() });
        assert!(screen.has("problem"), "{page:?}");
        screen.show(View { sharing: SharingState::Asking, ..failed });
        assert!(!screen.has("problem"), "{page:?}");
    }
}

#[test]
fn a_confirmation_is_answered_with_its_id() {
    for page in [None, Some(Page::Composer)] {
        for (button, answer) in [("allow", true), ("cancel", false)] {
            let mut screen = Screen::new(View { page, ..fixtures::confirming() }, fixtures::setup());
            screen.click(button);
            let Order::Answer { id, approved } = screen.order() else { panic!("an answer") };
            assert_eq!((id.as_str(), approved), ("send", answer));
        }
    }
}

#[test]
fn a_request_for_more_steps_says_how_many_and_is_answered() {
    for page in [None, Some(Page::Composer)] {
        let mut screen = resting();
        let said = screen.hears(|bar, tx| bar.show(fixtures::asking_for_steps(), tx));
        assert!(matches!(said.as_slice(), [(text, _)] if text.starts_with("Allow 14 more steps? The task")), "{said:?}");
        screen.show(View { page, ..fixtures::asking_for_steps() });
        screen.click("allow");
        assert!(matches!(screen.order(), Order::Answer { id, approved: true } if id == "steps"));
    }
}

/// Shows `view`, which asks something, for long enough that keys answer it.
fn asked(view: View) -> Screen {
    let mut screen = Screen::new(view, fixtures::setup());
    screen.read();
    screen
}

#[test]
fn a_confirmation_is_answered_with_the_keyboard() {
    for page in [None, Some(Page::Composer)] {
        let confirming = || asked(View { page, ..fixtures::confirming() });
        let mut screen = confirming();
        screen.press(Key::Escape);
        assert!(matches!(screen.order(), Order::Answer { id, approved: false } if id == "send"), "{page:?}");

        let mut screen = confirming();
        screen.press(Key::Enter);
        assert!(screen.orders.try_recv().is_err(), "Return alone allows nothing");
        screen.hold_allow(false);
        assert!(screen.orders.try_recv().is_err(), "the action would meet the keys that are still held");
        screen.let_go();
        assert!(matches!(screen.order(), Order::Answer { id, approved: true } if id == "send"), "{page:?}");

        // The button that has the focus does not matter.
        let mut screen = confirming();
        while screen.focused().as_deref() != Some("cancel") {
            screen.press(Key::Tab);
        }
        screen.hold_allow(false);
        screen.let_go();
        assert!(matches!(screen.order(), Order::Answer { approved: true, .. }), "{page:?}");

        // Escape takes it back while the keys are held.
        let mut screen = confirming();
        screen.hold_allow(false);
        screen.runtime.key(KeyEvent { key: Key::Escape, mods: Mods::CMD | Mods::CTRL });
        screen.runtime.frame(1.0 / 60.0);
        screen.let_go();
        assert!(matches!(screen.order(), Order::Answer { approved: false, .. }), "{page:?}");
    }
}

#[test]
fn a_question_that_comes_back_does_not_answer_to_keys_at_once() {
    let asking = |page| View { page, ..fixtures::confirming() };
    let mut screen = Screen::of(Part::Page, false, asking(Some(Page::Composer)), fixtures::setup());
    screen.read();
    // The user holds the Voice shortcut, which closes the page, and does not answer.
    screen.show(asking(None));
    screen.runtime.update(|bar, tx| bar.show(asking(Some(Page::Composer)), tx));
    screen.runtime.frame(1.0 / 60.0);
    screen.poll();
    screen.hold_allow(false);
    screen.let_go();
    screen.press(Key::Escape);
    assert!(screen.orders.try_recv().is_err(), "the user may be typing elsewhere");
    screen.read();
    screen.hold_allow(false);
    screen.let_go();
    assert!(matches!(screen.order(), Order::Answer { approved: true, .. }));
}

#[test]
fn keys_meant_for_something_else_answer_nothing() {
    let mut screen = resting();
    // Nothing has been polled for a while.
    screen.settle();
    screen.runtime.update(|bar, tx| bar.show(fixtures::confirming(), tx));
    screen.runtime.frame(1.0 / 60.0);
    screen.poll();
    screen.hold_allow(false);
    screen.let_go();
    screen.runtime.key(KeyEvent { key: Key::Escape, mods: Mods::NONE });
    screen.runtime.frame(1.0 / 60.0);
    assert!(screen.orders.try_recv().is_err(), "it has only just appeared");
    screen.read();
    screen.hold_allow(true);
    screen.let_go();
    screen.runtime.repeat_key(KeyEvent { key: Key::Escape, mods: Mods::NONE });
    screen.settle();
    assert!(screen.orders.try_recv().is_err(), "they were held before");

    // The keys go elsewhere before they are let go.
    screen.runtime.window_focus(true);
    screen.settle();
    screen.hold_allow(false);
    screen.runtime.physical_input(PhysicalInput::FocusLost);
    screen.runtime.window_focus(false);
    screen.settle();
    screen.poll();
    assert!(screen.orders.try_recv().is_err(), "they may still be held");

    // Another one takes its place before the keys are let go.
    screen.hold_allow(false);
    let mut other = fixtures::confirming();
    other.confirmation.as_mut().unwrap().request.id = "another".into();
    screen.show(other);
    screen.let_go();
    assert!(screen.orders.try_recv().is_err(), "the user has not seen this one");

    // The first-run setup does not show it.
    let mut screen = asked(View { page: Some(Page::Welcome), ..fixtures::confirming() });
    screen.hold_allow(false);
    screen.let_go();
    assert!(screen.orders.try_recv().is_err());
}

#[test]
fn a_confirmation_has_the_keys_until_it_is_answered() {
    // Each system writes it in its own way.
    let escape = Chord::new(ChordKey::Escape).label();
    let mut screen = resting();
    screen.show(fixtures::confirming());
    assert_eq!(screen.window.lock().unwrap()[..2], ["show", "take keys"]);
    assert!(screen.has_text(&escape));
    screen.window.lock().unwrap().clear();
    screen.show(fixtures::working());
    assert_eq!(*screen.window.lock().unwrap(), ["give keys back"]);
    assert!(matches!(screen.setup_order(), SetupOrder::ReturnFocus));

    // The keys stay where they are when only the page closes.
    let mut screen = Screen::new(View { page: Some(Page::Composer), ..fixtures::confirming() }, fixtures::setup());
    screen.window.lock().unwrap().clear();
    screen.show(fixtures::confirming());
    assert!(screen.window.lock().unwrap().is_empty());

    // One that appears on an open page calls them back from another window.
    let mut screen = Screen::new(fixtures::on(Page::Agent), fixtures::setup());
    screen.window.lock().unwrap().clear();
    screen.show(View { page: Some(Page::Agent), ..fixtures::confirming() });
    assert_eq!(*screen.window.lock().unwrap(), ["take keys"]);

    // Where the compact bar cannot have them, it does not promise them.
    let mut compact = Screen::of(Part::Compact, false, View::default(), fixtures::setup());
    compact.show(fixtures::confirming());
    assert!(!compact.window.lock().unwrap().contains(&"take keys"));
    assert!(compact.has("allow") && !compact.has_text(&escape));
}

#[test]
fn a_reply_is_dismissed_by_a_click() {
    let mut screen = Screen::new(fixtures::replying(), fixtures::setup());
    screen.click("notice");
    assert!(matches!(screen.order(), Order::DismissNotice));
}

#[test]
fn a_paused_task_leaves_room_to_close_the_text_field_on_a_narrow_screen() {
    let mut screen = Screen::new(fixtures::cut_off(Some(Page::Composer)), fixtures::setup());
    screen.runtime.set_viewport((460.0, 320.0), 1.0);
    screen.settle();
    for key in ["settings", "memory", "pin", "continue", "stop", "screen", "mic", "collapse"] {
        assert!(screen.is_in_sight(key), "{key}");
    }
    screen.click("collapse");
    assert!(matches!(screen.order(), Order::Close));
}

#[test]
fn what_was_cut_off_goes_on_from_the_notice_and_the_text_field() {
    for page in [None, Some(Page::Composer)] {
        let mut screen = Screen::new(fixtures::cut_off(page), fixtures::setup());
        assert!(screen.is_in_sight("continue"));
        screen.click("continue");
        assert!(matches!(screen.order(), Order::Continue));
        // A turn runs, or there is nothing left.
        screen.show(View { unfinished: None, ..fixtures::cut_off(page) });
        assert!(!screen.has("continue"));
    }
    // A notice about something else does not offer it.
    let other = View { offers_to_continue: false, ..fixtures::cut_off(None) };
    assert!(!Screen::new(other, fixtures::setup()).has("continue"));
}

#[test]
fn what_failed_can_be_tried_again() {
    for page in [None, Some(Page::Composer)] {
        for has_rest in [true, false] {
            let mut screen = Screen::new(fixtures::failed(page, has_rest), fixtures::setup());
            assert!(screen.is_in_sight("retry") && !screen.has("continue"));
            screen.click("retry");
            // What is done already is not done twice.
            let order = screen.order();
            assert!(if has_rest { matches!(order, Order::Continue) } else { matches!(order, Order::Repeat) });
        }
    }
}

#[test]
fn a_pinned_instruction_runs_with_one_click_and_its_star_removes_it() {
    let mut screen = Screen::new(fixtures::on(Page::Composer), fixtures::pinned());
    screen.write("draft", "unfinished");
    screen.click("run-Play some jazz");
    assert!(matches!(screen.order(), Order::Run(text) if text == "Play some jazz"));
    screen.click("send");
    assert!(matches!(screen.order(), Order::Submit(text) if text == "unfinished"), "the draft is still there");
    screen.click("unpin-Play some jazz");
    assert!(matches!(screen.setup_order(), SetupOrder::Unpin(text) if text == "Play some jazz"));
}

#[test]
fn the_star_pins_what_is_typed_or_else_the_last_instruction() {
    let asked = "What is on my calendar today?";
    let mut screen = Screen::new(fixtures::on(Page::Composer), fixtures::setup());
    assert!(!screen.has("pin"), "there is nothing to pin");
    screen.show(fixtures::answered("Nothing.".into()));
    screen.click("pin");
    assert!(matches!(screen.setup_order(), SetupOrder::Pin(text) if text == asked));
    screen.set_up(SetupView { pinned: vec![asked.into()], ..fixtures::setup() });
    screen.click("pin");
    assert!(matches!(screen.setup_order(), SetupOrder::Unpin(text) if text == asked));
    screen.write("draft", " Play some jazz ");
    screen.click("pin");
    assert!(matches!(screen.setup_order(), SetupOrder::Pin(text) if text == "Play some jazz"));
}

#[test]
fn the_text_field_shows_what_was_cut_off_before_a_restart() {
    let view = View { activity: Vec::new(), ..fixtures::cut_off(Some(Page::Composer)) };
    assert!(Screen::new(view, fixtures::setup()).has_text("Archive last month's invoices"));
}

#[test]
fn a_session_can_be_stopped_and_leads_to_its_settings() {
    let mut screen = Screen::new(fixtures::working(), fixtures::setup());
    screen.click("stop");
    assert!(matches!(screen.order(), Order::Stop));
    screen.click("access");
    assert!(matches!(screen.order(), Order::Open(Page::Access)));
}

#[test]
fn the_text_field_distinguishes_stopping_the_task_from_turning_off_the_microphone() {
    let page = Some(Page::Composer);
    let mut screen = Screen::new(View { page, ..fixtures::working() }, fixtures::setup());
    assert!(screen.has_text("Stop"));
    screen.click("stop");
    assert!(matches!(screen.order(), Order::Stop));

    screen.show(View { page, ..fixtures::listening() });
    assert_ne!(screen.element("mic").fill, screen.element("screen").fill);
    screen.click("mic");
    assert!(matches!(screen.order(), Order::ToggleVoice));
    screen.click("screen");
    assert!(matches!(screen.order(), Order::Open(Page::Access)));
}

#[test]
fn a_watch_can_be_seen_and_stopped_and_outlasts_a_hidden_bar() {
    let mut screen = Screen::new(fixtures::watching(), fixtures::setup());
    assert!(screen.has_text("Watching") && !screen.has("session-mark"));
    let label = screen.element("session").label.unwrap();
    assert_eq!(label, "Watching whether the download of ubuntu.iso in Firefox has finished");
    screen.click("stop");
    assert!(matches!(screen.order(), Order::Stop));
    screen.show(View { sharing: SharingState::On, ..fixtures::working() });
    assert!(screen.has_text("Working"));

    screen.show(fixtures::watching());
    let (x, y) = screen.runtime.find("session").unwrap();
    screen.runtime.secondary_down(x, y);
    screen.runtime.secondary_up(x, y);
    screen.settle();
    screen.window.lock().unwrap().clear();
    screen.click("menu-hide");
    assert!(screen.orders.try_recv().is_err(), "it goes on");
    assert_eq!(screen.window.lock().unwrap().last(), Some(&"hide"));
    let text = "ubuntu.iso is there.";
    let reply = Activity { kind: ActivityKind::Reply, text: text.into() };
    let told = View { notice: Some(text.into()), activity: vec![reply], sharing: SharingState::On, ..View::default() };
    let said = screen.hears(|bar, tx| bar.show(told, tx));
    assert_eq!(said, [(text.to_owned(), LiveRegion::Polite)], "once");
    assert!(screen.window.lock().unwrap().contains(&"show") && screen.has_text(text));
}

/// The settings while the user presses new keys for the voice.
fn recording() -> Screen {
    let mut screen = Screen::new(fixtures::on(Page::Access), fixtures::setup());
    screen.click("shortcut-voice");
    assert!(matches!(screen.setup_order(), SetupOrder::RecordShortcut));
    assert!(screen.has_text("Press keys…"));
    screen
}

#[test]
fn new_keys_are_recorded_in_the_settings() {
    let mut screen = recording();
    screen.press_all(Mods::ALT, PhysicalKeyCode::KeyK, Key::Text("k".into()));
    let order = screen.setup_order();
    let SetupOrder::UseShortcut { key: Hotkey::Voice, keys: Some(keys) } = order else { panic!("other keys were asked for") };
    assert_eq!(keys, "alt+k");
    assert!(!screen.has_text("Press keys…"));

    let mut screen = recording();
    screen.press_all(Mods::NONE, PhysicalKeyCode::Backspace, Key::Backspace);
    assert!(matches!(screen.setup_order(), SetupOrder::UseShortcut { key: Hotkey::Voice, keys: None }));
}

#[test]
fn a_shortcut_needs_a_modifier() {
    let mut screen = recording();
    screen.press_all(Mods::NONE, PhysicalKeyCode::KeyK, Key::Text("k".into()));
    assert!(screen.setup_orders.try_recv().is_err(), "typing would become a shortcut");
    screen.press_all(Mods::ALT, PhysicalKeyCode::KeyK, Key::Text("k".into()));
    assert!(matches!(screen.setup_order(), SetupOrder::UseShortcut { keys: Some(_), .. }), "the user can go on");
}

#[test]
fn the_old_keys_come_back_when_the_user_presses_no_new_ones() {
    let mut screen = recording();
    screen.press_all(Mods::NONE, PhysicalKeyCode::Escape, Key::Escape);
    assert!(matches!(screen.setup_order(), SetupOrder::KeepShortcuts));
    assert!(screen.orders.try_recv().is_err(), "the page stays open");

    let mut screen = recording();
    screen.show(View::default());
    assert!(matches!(screen.setup_order(), SetupOrder::KeepShortcuts));
}

#[test]
fn a_shortcut_that_does_not_work_says_so() {
    let mut setup = fixtures::setup();
    setup.shortcuts[2].choice.as_mut().unwrap().is_granted = false;
    let screen = Screen::new(fixtures::on(Page::Access), setup);
    let problem = "Ctrl+Alt+Space for Stop is taken by the desktop or another program. Choose other keys.";
    assert!(screen.has_text(problem));

    let mut screen = Screen::new(fixtures::on(Page::Access), fixtures::setup());
    let problem = "Ctrl+Space is already the shortcut for Voice.";
    let setup = SetupView { shortcut_problem: Some(problem.into()), ..fixtures::setup() };
    let said = screen.hears(|bar, tx| bar.show_setup(setup, tx));
    assert!(said.iter().any(|(text, _)| text == problem), "{said:?}");
    assert!(screen.has_text(problem));
}

#[test]
fn keys_that_the_desktop_decides_are_only_shown() {
    let mut setup = fixtures::setup();
    setup.shortcuts.iter_mut().for_each(|shortcut| shortcut.choice = None);
    let screen = Screen::new(fixtures::on(Page::Access), setup);
    assert!(screen.has_text("Ctrl+Space") && !screen.has("shortcut-voice"));
}

const TALK_HINT: &str = "Hold Ctrl+Space while you talk, then let go. Tap it to keep listening.";

#[test]
fn the_settings_and_the_setup_say_how_to_talk() {
    let mut screen = Screen::new(fixtures::on(Page::Access), fixtures::setup());
    assert!(screen.has_text(TALK_HINT));
    let mut setup = fixtures::setup();
    setup.shortcuts.iter_mut().for_each(|shortcut| shortcut.choice = None);
    screen.set_up(setup);
    assert!(screen.has_text(TALK_HINT), "the desktop's own keys can be held too");

    let mut screen = Screen::new(fixtures::on(Page::Welcome), fixtures::setup());
    screen.click("Access");
    assert!(screen.has_text(TALK_HINT));
    let bottom = |text: &str| {
        let elements = screen.runtime.elements();
        let element =
            elements.iter().find(|element| element.text.as_deref() == Some(text)).unwrap_or_else(|| panic!("no {text}"));
        element.rect[1] + element.rect[3]
    };
    let last = bottom("Type: Ctrl+Shift+J   Stop: Ctrl+Alt+Space   Repeat: Ctrl+Alt+R");
    let [_, top, _, height] = screen.element("permissions").rect;
    assert!(last <= top + height, "all of it can be read without scrolling");
}

#[test]
fn keys_that_do_not_work_are_not_explained() {
    let mut setup = fixtures::setup();
    setup.shortcuts[0].choice.as_mut().unwrap().is_granted = false;
    let screen = Screen::new(fixtures::on(Page::Access), setup.clone());
    assert!(!screen.has_text(TALK_HINT));
    assert_eq!(Screen::new(View::default(), setup).help("talk"), "Talk");
}

#[test]
fn the_microphone_names_the_keys_to_hold() {
    let mut setup = fixtures::setup();
    setup.shortcuts[0].keys = "Alt+K".into();
    for (view, key) in [(View::default(), "talk"), (fixtures::on(Page::Composer), "mic")] {
        assert_eq!(Screen::new(view, setup.clone()).help(key), "Talk (or hold Alt+K)");
    }
}

#[test]
fn escape_closes_a_page() {
    let mut screen = Screen::new(fixtures::on(Page::Memory), fixtures::setup());
    let event = KeyEvent { key: Key::Escape, mods: Default::default() };
    let handled = Arc::new(Mutex::new(false));
    let seen = Arc::clone(&handled);
    screen.runtime.update(move |bar, tx| *seen.lock().unwrap() = bar.key(&event, tx));
    assert!(*handled.lock().unwrap());
    assert!(matches!(screen.order(), Order::Close));
}

#[test]
fn a_model_is_chosen_from_its_menu() {
    let mut screen = Screen::new(fixtures::on(Page::Agent), fixtures::setup());
    let (x, y) = screen.runtime.find("claude-subscription-action").unwrap();
    // The menu lies left of the button.
    for at in [(x - 150.0, y), (x - 150.0, y + 64.0)] {
        screen.runtime.pointer_down(at.0, at.1);
        screen.runtime.pointer_up(at.0, at.1);
        screen.settle();
    }
    let SetupOrder::UseAgent { id, model } = screen.setup_order() else { panic!("a choice") };
    assert_eq!((id.as_str(), model.as_str()), ("claude-subscription", "haiku"));
}

#[test]
fn a_key_stays_in_the_field_until_it_is_saved() {
    let mut setup = fixtures::setup();
    setup.agents.retain(|agent| agent.id == "openai-api");
    let mut screen = Screen::new(fixtures::on(Page::Agent), setup.clone());
    screen.click("openai-api-action");
    assert!(screen.setup_orders.try_recv().is_err(), "there is no key yet");
    screen.write("openai-api-key", " sk-made-up ");
    screen.click("openai-api-action");
    let SetupOrder::SaveKey { id, key } = screen.setup_order() else { panic!("the key") };
    assert_eq!((id.as_str(), key.as_str()), ("openai-api", "sk-made-up"));

    // It was refused, and the user tries it again.
    screen.set_up(SetupView { message: Some("Check your API key.".into()), ..setup.clone() });
    screen.click("openai-api-action");
    assert!(matches!(screen.setup_order(), SetupOrder::SaveKey { key, .. } if key == "sk-made-up"));

    let mut saved = setup.clone();
    saved.agents[0].status = AgentStatus::Ready;
    screen.set_up(saved);
    screen.set_up(setup);
    screen.click("openai-api-action");
    assert!(screen.setup_orders.try_recv().is_err(), "the field is empty again");
}

#[test]
fn a_key_from_the_environment_cannot_be_removed() {
    let mut setup = fixtures::setup();
    setup.agents.retain(|agent| agent.id == "openai-api");
    setup.agents[0].status = AgentStatus::FromEnvironment;
    let screen = Screen::new(fixtures::on(Page::Agent), setup);
    assert!(!screen.has("openai-api-action"));
}

#[test]
fn notes_are_added_and_forgotten() {
    let mut screen = Screen::new(fixtures::on(Page::Memory), fixtures::setup());
    screen.write("note-name", "Tone");
    screen.write("note-text", "Be brief");
    screen.click("add-note");
    let SetupOrder::Remember { kind, name, text } = screen.setup_order() else { panic!("a note") };
    assert_eq!((kind, name.as_str(), text.as_str()), (NoteKind::Preference, "Tone", "Be brief"));

    // It was refused, and the user tries it again.
    screen.set_up(SetupView { note_problem: Some("Not now".into()), ..fixtures::setup() });
    screen.click("add-note");
    assert!(matches!(screen.setup_order(), SetupOrder::Remember { name, .. } if name == "Tone"));
    let mut saved = fixtures::setup();
    saved.notes.push(Note {
        id: "4".into(),
        scope: MemoryScope::Preference,
        key: "Tone".into(),
        content: "Be brief".into(),
        updated_at: 0.0,
    });
    screen.set_up(saved);
    screen.click("add-note");
    assert!(screen.setup_orders.try_recv().is_err(), "the fields are empty again");
    screen.click("forget-2");
    assert!(matches!(screen.setup_order(), SetupOrder::Forget(id) if id == "2"));
}

#[test]
fn a_word_needs_nothing_but_itself() {
    let mut screen = Screen::new(fixtures::on(Page::Memory), fixtures::setup());
    screen.write("note-name", "Nguyen");
    screen.click("add-note");
    assert!(screen.setup_orders.try_recv().is_err(), "a preference needs a text");
    screen.click("note-kind-trigger");
    screen.click("option3");
    // One with this name is there already, but the user is still writing.
    let mut setup = fixtures::setup();
    setup.notes[2].key = "Nguyen".into();
    setup.notes[2].content.clear();
    screen.set_up(setup.clone());
    screen.click("add-note");
    let SetupOrder::Remember { kind, name, text } = screen.setup_order() else { panic!("a word") };
    assert_eq!((kind, name.as_str(), text.as_str()), (NoteKind::Word, "Nguyen", ""));
    setup.minimal = true;
    screen.set_up(setup);
    screen.click("add-note");
    assert!(screen.setup_orders.try_recv().is_err(), "the fields are empty again");
}

#[test]
fn the_first_run_tells_why_the_screen_is_not_shared() {
    let mut view = fixtures::on(Page::Welcome);
    let mut screen = Screen::new(view.clone(), fixtures::fresh());
    screen.click("use-claude-subscription");
    assert!(!screen.has_text("Not allowed."));
    view.activity.push(Activity { kind: ActivityKind::Problem, text: "Not allowed.".into() });
    screen.show(view);
    assert!(screen.has_text("Not allowed."));
}

#[test]
fn the_first_run_goes_from_agent_to_voice() {
    let mut screen = Screen::new(fixtures::on(Page::Welcome), fixtures::fresh());
    assert!(!screen.has("collapse"), "there is nothing to use yet");
    screen.click("use-claude-subscription");
    assert!(matches!(screen.setup_order(), SetupOrder::UseAgent { id, .. } if id == "claude-subscription"));
    screen.click("continue");
    screen.click("download");
    assert!(matches!(screen.setup_order(), SetupOrder::Download));
    screen.runtime.update(|bar, tx| bar.show_setup(fixtures::setup(), tx));
    screen.settle();
    screen.click("start");
    assert!(matches!(screen.setup_order(), SetupOrder::Finish));
    assert!(matches!(screen.order(), Order::Close));
}

#[test]
fn connecting_an_agent_by_hand_leads_on() {
    let mut connecting = fixtures::fresh();
    connecting.detected = Some(Vec::new());
    connecting.connecting = Some("claude-subscription".into());
    let mut screen = Screen::new(fixtures::on(Page::Welcome), connecting);
    assert!(!screen.has("continue"));
    screen.runtime.update(|bar, tx| bar.show_setup(fixtures::setup(), tx));
    screen.settle();
    assert!(screen.has("continue"));
}

#[test]
fn the_mark_moves_only_while_something_is_going_on() {
    let mut screen = resting();
    let mut moves = |view: View| {
        screen.show(view);
        // Long enough for the mark to come to rest.
        let mut moved = false;
        for step in 1..=200 {
            let moved_now = Arc::new(Mutex::new(false));
            let seen = Arc::clone(&moved_now);
            screen.runtime.update(move |bar, tx| *seen.lock().unwrap() = bar.poll(tx.clock() + f64::from(step) * 0.05, tx));
            moved = *moved_now.lock().unwrap();
        }
        moved
    };
    assert!(!moves(View::default()));
    assert!(moves(fixtures::working()));
    assert!(!moves(View { page: Some(Page::Access), ..fixtures::working() }));
    assert!(!moves(fixtures::confirming()));
    assert!(moves(fixtures::working()));
    assert!(!moves(View { microphone: Microphone::Off, ..View::default() }));
}

#[test]
fn two_windows_take_turns_where_the_bar_cannot_get_the_keys() {
    let part = |part| Screen::of(part, false, View::default(), fixtures::setup());
    let (mut compact, mut page) = (part(Part::Compact), part(Part::Page));
    let calls = |screen: &Screen| std::mem::take(&mut *screen.window.lock().unwrap());
    calls(&page);
    assert_eq!(calls(&compact), ["show"]);

    compact.show(fixtures::on(Page::Agent));
    page.show(fixtures::on(Page::Agent));
    assert_eq!(calls(&compact), ["hide", "take keys"]);
    assert_eq!(calls(&page), ["resize", "show", "take keys", "resize"]);
    let [x, y, w, _] = page.place();
    assert_eq!([x, y, w], [0.0, 0.0, bar::PAGE_WIDTH], "it fills its window");

    compact.show(View::default());
    page.show(View::default());
    assert_eq!(calls(&compact), ["show", "give keys back"]);
    assert_eq!(calls(&page)[..2], ["hide", "give keys back"]);
    assert!(compact.setup_orders.try_recv().is_err(), "the page gives the focus back");
    assert!(matches!(page.setup_order(), SetupOrder::ReturnFocus));
}

#[test]
fn a_page_that_gets_no_keys_makes_its_window_anew_once() {
    let opened = |gets_keys: bool| {
        let mut screen = resting();
        screen.show(fixtures::on(Page::Composer));
        screen.runtime.window_focus(gets_keys);
        screen.settle();
        for now in [0.05, 1_000.0, 2_000.0] {
            screen.runtime.update(move |bar, tx| {
                bar.poll(now, tx);
            });
        }
        screen.window.lock().unwrap().clone()
    };
    assert_eq!(opened(true), ["show", "take keys"]);
    assert_eq!(opened(false), ["show", "take keys", "renew"]);
}

#[test]
fn a_bar_that_keeps_all_keys_lets_go_when_the_pointer_leaves() {
    let mut screen = Screen::of(Part::Whole, true, fixtures::on(Page::Agent), fixtures::setup());
    screen.window.lock().unwrap().clear();
    let [x, y, w, h] = screen.place();
    let mut calls_at = |(x, y)| {
        screen.runtime.pointer_move(x, y);
        screen.settle();
        screen.poll();
        std::mem::take(&mut *screen.window.lock().unwrap())
    };
    assert_eq!(calls_at((x + w / 2.0, y + h / 2.0)), ["take keys"]);
    assert_eq!(calls_at((x + w / 2.0, y - 50.0)), ["give keys back"]);
}

#[test]
fn a_page_that_shrinks_away_from_the_pointer_keeps_the_keys() {
    let mut screen = Screen::of(Part::Whole, true, fixtures::on(Page::Agent), fixtures::setup());
    let [x, y, w, _] = screen.place();
    screen.runtime.pointer_move(x + w / 2.0, y + 20.0);
    screen.settle();
    screen.window.lock().unwrap().clear();
    screen.show(fixtures::on(Page::Composer));
    screen.poll();
    assert!(screen.place()[1] > y + 20.0);
    assert!(screen.window.lock().unwrap().is_empty());
    for (at, call) in [(screen.place()[1] + 20.0, "take keys"), (y, "give keys back")] {
        screen.runtime.pointer_move(x + w / 2.0, at);
        screen.settle();
        screen.poll();
        assert_eq!(std::mem::take(&mut *screen.window.lock().unwrap()), [call]);
    }
}

#[test]
fn the_keys_go_back_when_the_pointer_leaves_a_page_that_shrank_under_it() {
    let mut screen = Screen::of(Part::Whole, true, fixtures::on(Page::Agent), fixtures::setup());
    let [x, y, w, h] = screen.place();
    screen.runtime.pointer_move(x + w / 2.0, y + h - 5.0);
    screen.settle();
    screen.show(fixtures::on(Page::Composer));
    screen.poll();
    screen.window.lock().unwrap().clear();
    screen.runtime.pointer_move(x + w / 2.0, y);
    screen.settle();
    screen.poll();
    assert_eq!(*screen.window.lock().unwrap(), ["give keys back"]);
}

#[test]
fn an_open_list_keeps_the_keys_until_it_is_closed() {
    let mut screen = Screen::of(Part::Whole, true, fixtures::on(Page::Agent), fixtures::setup());
    let [x, y, w, h] = screen.place();
    screen.click("claude-subscription-model-trigger");
    screen.poll();
    screen.window.lock().unwrap().clear();
    for at in [y + h / 2.0, y - 50.0] {
        screen.runtime.pointer_move(x + w / 2.0, at);
        screen.settle();
        screen.poll();
        assert!(screen.window.lock().unwrap().is_empty());
    }
    screen.press(Key::Escape);
    screen.settle();
    screen.poll();
    assert_eq!(*screen.window.lock().unwrap(), ["give keys back"]);
}

#[test]
fn a_bar_that_keeps_all_keys_asks_once_though_sway_takes_them_away_to_give_them() {
    let mut screen = Screen::of(Part::Whole, true, fixtures::on(Page::Agent), fixtures::setup());
    screen.runtime.window_focus(true);
    screen.settle();
    screen.window.lock().unwrap().clear();
    let [x, y, w, h] = screen.place();
    for step in 0..5 {
        screen.runtime.pointer_move(x + w / 2.0 + step as f32, y + h / 2.0);
        screen.runtime.frame(1.0 / 60.0);
        screen.runtime.window_focus(false);
        screen.runtime.frame(1.0 / 60.0);
        screen.poll();
        screen.runtime.window_focus(true);
        screen.runtime.frame(1.0 / 60.0);
        screen.poll();
    }
    screen.runtime.pointer_move(x + w / 2.0, y + h / 2.0);
    screen.settle();
    screen.poll();
    assert_eq!(*screen.window.lock().unwrap(), ["take keys"]);
}

#[test]
fn a_long_confirmation_can_be_read_to_its_end() {
    for page in [None, Some(Page::Composer)] {
        let height = |reason: String| {
            let screen = Screen::new(View { page, ..fixtures::asking_to(reason) }, fixtures::setup());
            let whole = screen
                .runtime
                .elements()
                .into_iter()
                .find(|element| element.text.as_deref().is_some_and(|text| text.starts_with("everything")));
            let whole = whole.expect("the reason").rect[3];
            assert!(screen.is_in_sight("allow") && screen.is_in_sight("cancel"));
            let shown = screen.element("reason");
            (screen.place()[3], shown.rect[3], whole, shown.focusable)
        };
        let (short, ..) = height(fixtures::long(2));
        let (long, shown, whole, _) = height(fixtures::long(60));
        assert!(long > short && shown >= whole - 1.0, "{page:?}: {shown} of {whole}");
        let (_, shown, whole, is_reachable) = height(fixtures::long(400));
        assert!(shown < whole && is_reachable, "the keyboard can scroll it");
    }
}

#[test]
fn a_press_answers_only_the_confirmation_it_began_on() {
    for page in [None, Some(Page::Composer)] {
        let mut screen = Screen::new(View { page, ..fixtures::confirming() }, fixtures::setup());
        let (x, y) = screen.runtime.find("allow").unwrap();
        screen.runtime.pointer_down(x, y);
        let mut other = View { page, ..fixtures::confirming() };
        other.confirmation.as_mut().unwrap().request.id = "another".into();
        screen.show(other);
        screen.runtime.pointer_up(x, y);
        screen.settle();
        assert!(screen.orders.try_recv().is_err());
    }
}

#[test]
fn the_text_field_keeps_the_last_answer() {
    let mut screen = Screen::new(fixtures::answered(fixtures::long(30)), fixtures::setup());
    let shown = screen.element("reply").rect;
    assert!(shown[3] > 40.0, "all of it: {shown:?}");
    assert!(screen.is_in_sight("reply") && screen.is_in_sight("collapse"));
    let asked = Activity { kind: ActivityKind::Instruction, text: "And tomorrow?".into() };
    let mut view = fixtures::answered("At two.".into());
    view.activity.push(asked);
    screen.show(view);
    assert!(!screen.has("reply") && screen.has("asked"));
}

#[test]
fn every_page_fits_a_small_screen_and_larger_text() {
    let last = [
        (Page::Composer, "collapse"),
        (Page::Agent, "refresh"),
        (Page::General, "collapse"),
        (Page::Access, "collapse"),
        (Page::Memory, "add-note"),
        (Page::History, "history-clear"),
    ];
    for (page, button) in last {
        for (area, text_scale) in [((480.0, 320.0), 1.0), ((1100.0, 700.0), 2.0)] {
            let mut screen = Screen::new(fixtures::on(page), fixtures::pinned());
            screen.runtime.set_viewport(area, 1.0);
            screen.runtime.set_system_text_scale(text_scale);
            screen.settle();
            let place = screen.runtime.state.place().1.unwrap();
            assert!(
                place.x >= 0.0 && place.right() <= area.0 && place.y >= 0.0 && place.bottom() <= area.1,
                "{page:?} {place:?}"
            );
            assert!(screen.is_in_sight(button), "{page:?} at {area:?}");
        }
    }
}

#[test]
fn larger_text_makes_the_bar_larger() {
    let mut screen = resting();
    let usual = screen.runtime.state.place().1.unwrap();
    screen.runtime.set_system_text_scale(1.5);
    screen.settle();
    let large = screen.runtime.state.place().1.unwrap();
    assert_eq!((large.w, large.h), (usual.w * 1.5, usual.h * 1.5));
    assert_eq!(screen.runtime.state.place().0, AREA, "the window is the same");
}

#[test]
fn the_bar_can_be_used_with_the_keyboard() {
    let mut screen = resting();
    screen.press(Key::Tab);
    assert_eq!(screen.focused().as_deref(), Some("write"));
    screen.press(Key::Enter);
    assert!(matches!(screen.order(), Order::Open(Page::Composer)));

    let mut screen = Screen::new(fixtures::replying(), fixtures::setup());
    screen.press(Key::Tab);
    screen.press(Key::Enter);
    assert!(matches!(screen.order(), Order::DismissNotice));
}

#[test]
fn the_menu_can_be_used_with_the_keyboard() {
    let mut screen = resting();
    screen.open_menu();
    assert_eq!(screen.focused().as_deref(), Some("menu-talk"));
    screen.press(Key::Tab);
    assert!(screen.focused().is_some_and(|key| key.starts_with("menu-")), "what is behind it is out of reach");
    screen.press(Key::Home);
    screen.press(Key::Down);
    screen.press(Key::Enter);
    assert!(matches!(screen.order(), Order::Open(Page::Composer)));
}

#[test]
fn what_appears_is_announced_once() {
    let mut screen = resting();
    let said = screen.hears(|bar, tx| bar.show(fixtures::confirming(), tx));
    let [(text, LiveRegion::Assertive)] = said.as_slice() else { panic!("{said:?}") };
    assert!(text.contains("Kontact") && text.contains("See you at eight"));
    assert!(screen.hears(|bar, tx| bar.show(fixtures::confirming(), tx)).is_empty(), "it is the same one");
    let said = screen.hears(|bar, tx| bar.show(fixtures::replying(), tx));
    assert!(matches!(said.as_slice(), [(text, LiveRegion::Polite)] if text.contains("Robin")), "{said:?}");

    let said = screen.hears(|bar, tx| bar.show(View { page: None, ..fixtures::answered("At two.".into()) }, tx));
    assert_eq!(said, [("At two.".to_owned(), LiveRegion::Polite)]);

    // The window of the pages is not seen then.
    let mut page = Screen::of(Part::Page, false, View::default(), fixtures::setup());
    assert!(page.hears(|bar, tx| bar.show(fixtures::replying(), tx)).is_empty());
    page.show(fixtures::on(Page::Agent));
    let setup = SetupView { message: Some("Connected Claude.".into()), ..fixtures::setup() };
    let said = page.hears(|bar, tx| bar.show_setup(setup, tx));
    assert_eq!(said, [("Connected Claude.".to_owned(), LiveRegion::Polite)]);
}

#[test]
fn every_problem_of_the_settings_is_announced_before_what_was_deleted() {
    let mut page = Screen::of(Part::Page, false, View::default(), fixtures::setup());
    page.show(fixtures::on(Page::History));
    let problem = |text: &str| Some(text.to_owned());
    let setup = SetupView {
        note_problem: problem("note"),
        shortcut_problem: problem("shortcut"),
        voice_problem: problem("voice"),
        history_problem: problem("history"),
        download: cg_ui::setup::Download::Failed("download".into()),
        forgotten: fixtures::setup().notes.into_iter().take(1).collect(),
        ..fixtures::setup()
    };
    let said: Vec<_> = page.hears(|bar, tx| bar.show_setup(setup, tx)).into_iter().map(|(text, _)| text).collect();
    assert_eq!(said[..5], ["note", "shortcut", "download", "voice", "history"]);
    assert!(said.len() == 6 && said[5].starts_with("Deleted"), "{said:?}");
}

#[test]
fn a_key_is_removed_only_after_a_question() {
    let mut setup = fixtures::setup();
    setup.agents.retain(|agent| agent.id == "openrouter-api");
    let mut screen = Screen::new(fixtures::on(Page::Agent), setup);
    screen.click("openrouter-api-action");
    assert!(screen.setup_orders.try_recv().is_err());
    screen.click("openrouter-api-keep");
    assert!(!screen.has("openrouter-api-keep") && screen.setup_orders.try_recv().is_err());
    let remove = screen.runtime.find("openrouter-api-action").unwrap();
    for _ in 0..2 {
        screen.runtime.pointer_down(remove.0, remove.1);
        screen.runtime.pointer_up(remove.0, remove.1);
        screen.settle();
    }
    assert!(screen.setup_orders.try_recv().is_err(), "a double click removes nothing");
    screen.click("openrouter-api-action");
    screen.click("openrouter-api-remove");
    assert!(matches!(screen.setup_order(), SetupOrder::RemoveKey(id) if id == "openrouter-api"));
}

#[test]
fn deleted_notes_can_be_brought_back() {
    let mut setup = fixtures::setup();
    let mut screen = Screen::new(fixtures::on(Page::Memory), setup.clone());
    assert!(!screen.has("undo"));
    setup.forgotten = vec![setup.notes.remove(1)];
    screen.set_up(setup);
    screen.click("undo");
    assert!(matches!(screen.setup_order(), SetupOrder::RestoreNotes));
}

#[test]
fn routines_are_listed_by_their_steps_and_can_be_deleted() {
    let mut screen = Screen::new(fixtures::on(Page::Memory), fixtures::setup());
    assert!(screen.has_text("Open the budget → Export it as a PDF"));
    screen.click("forget-3");
    assert!(matches!(screen.setup_order(), SetupOrder::Forget(id) if id == "3"));
    let screen = Screen::new(fixtures::on(Page::Memory), fixtures::fresh());
    assert!(screen.has_text("Say “teach a routine” to add one."));
}

#[test]
fn the_history_tells_what_was_heard_and_done_and_why_something_was_not() {
    let screen = Screen::new(fixtures::on(Page::History), fixtures::setup());
    for text in ["Today", "Heard “Write to Sam that I will see them at eight”", "Typed “See you at eight”", "14:05"] {
        assert!(screen.has_text(text), "{text}");
    }
    assert!(screen.has_text("You did not allow it") && screen.has_text("You wrote “Save the draft”"));
    assert!(!Screen::new(fixtures::on(Page::History), fixtures::fresh()).has("history-clear"), "there is nothing to clear");
}

#[test]
fn the_history_is_cleared_only_after_a_question() {
    let mut screen = Screen::new(fixtures::on(Page::History), fixtures::setup());
    screen.click("history-clear");
    screen.click("history-keep");
    screen.click("history-clear");
    assert!(screen.setup_orders.try_recv().is_err());
    screen.click("history-delete");
    assert!(matches!(screen.setup_order(), SetupOrder::ClearHistory));
}

#[test]
fn a_button_that_cannot_be_used_says_so() {
    let screen = Screen::new(fixtures::on(Page::Memory), fixtures::setup());
    assert!(screen.element("add-note").disabled);
    let screen = Screen::new(fixtures::on(Page::Welcome), fixtures::fresh());
    assert!(screen.element("Voice").disabled && !screen.element("Agent").disabled);
}

#[test]
fn the_text_field_opens_at_once() {
    let mut screen = resting();
    screen.runtime.update(|bar, tx| bar.show(fixtures::on(Page::Composer), tx));
    screen.runtime.frame(1.0 / 60.0);
    assert_eq!(screen.place()[2], bar::PAGE_WIDTH);
}

#[test]
fn matching_ring_phases_exit_and_reverse_the_same_way() {
    use cg_ui::mark::{Mark, Mood};
    let poses = |turns: f32| {
        let mut mark = Mark::default();
        mark.set_mood(Mood::Working);
        mark.step((turns * std::f32::consts::TAU + 1.0) / 0.7);
        let mut result = vec![];
        for mood in [Mood::Listening, Mood::Working, Mood::Resting] {
            mark.set_mood(mood);
            mark.step(0.05);
            for op in mark.shape(rune::Color::WHITE).ops {
                let rune::shape::Op::Stroke { points, .. } = op else { panic!("expected a stroke") };
                result.extend(points.into_iter().flatten());
            }
        }
        assert!(!mark.step(2.0));
        result
    };
    let a = poses(1.0);
    let b = poses(5.0);
    assert_eq!(a.len(), 84);
    for (x, y) in a.iter().zip(b) {
        assert!((*x - y).abs() < 0.001);
    }
}

#[test]
fn only_the_compact_window_ticks_for_a_visible_session() {
    for part in [Part::Compact, Part::Page] {
        let mut screen = Screen::of(part, false, View::default(), fixtures::setup());
        for page in [Some(Page::Agent), None] {
            screen.show(View { page, ..fixtures::working() });
            screen
                .runtime
                .update(|bar, tx| assert_eq!(bar.poll(tx.clock() + 1.0 / 60.0, tx), part == Part::Compact && page.is_none()));
        }
    }
}

#[test]
fn escape_snaps_the_composer_closed_but_collapse_resizes() {
    let final_place = resting().place();
    for keyboard in [true, false] {
        let mut screen = Screen::new(fixtures::on(Page::Composer), fixtures::setup());
        if keyboard {
            screen.runtime.update(|bar, tx| assert!(bar.key(&KeyEvent { key: Key::Escape, mods: Default::default() }, tx)));
            assert!(matches!(screen.order(), Order::CloseFromKeyboard));
        } else {
            screen.click("collapse");
            assert!(matches!(screen.order(), Order::Close));
        }
        screen.runtime.update(|bar, tx| bar.show(View { keyboard_composer_closes: keyboard as u64, ..View::default() }, tx));
        screen.runtime.frame(1.0 / 60.0);
        assert_eq!(screen.place() == final_place, keyboard);
    }
}

#[test]
fn escape_closes_the_composer_while_the_user_writes() {
    let mut screen = resting();
    screen.show(fixtures::on(Page::Composer));
    assert_eq!(screen.focused().as_deref(), Some("input"));
    screen.press(Key::Escape);
    assert!(matches!(screen.order(), Order::CloseFromKeyboard));
}

#[test]
fn the_session_mark_travels_only_with_motion() {
    for reduced in [false, true] {
        let mut screen = Screen::new(fixtures::listening(), fixtures::setup());
        screen.runtime.set_system_reduced_motion(reduced);
        screen.settle();
        let y = |s: &Screen| s.runtime.presented("session-mark").unwrap().0[1];
        let start = y(&screen);
        screen.runtime.update(|bar, tx| bar.show(fixtures::working(), tx));
        for _ in 0..4 {
            screen.runtime.frame(1.0 / 60.0);
        }
        let middle = y(&screen);
        screen.settle();
        let end = y(&screen);
        assert!(end < start);
        if reduced {
            assert_eq!(middle, end)
        } else {
            assert!(end < middle && middle < start, "{start} {middle} {end}")
        }
        screen.show(fixtures::listening());
        assert_eq!(y(&screen), start);
        screen.click("session");
        assert!(matches!(screen.order(), Order::Open(Page::Composer)));
    }
}

#[test]
fn buttons_cancel_on_drag_out_and_activate_once_on_click() {
    for (view, key) in [(View::default(), "talk"), (fixtures::confirming(), "allow")] {
        let mut screen = Screen::new(view, fixtures::setup());
        screen.drag(key, (150.0, -120.0));
        assert!(screen.orders.try_recv().is_err());
        screen.click(key);
        screen.order();
        assert!(screen.orders.try_recv().is_err());
    }
}

#[test]
fn menu_opens_from_either_edge_and_accepts_input_immediately() {
    for position in [Position::BottomCenter, Position::TopCenter] {
        let mut screen = Screen::new(View::default(), SetupView { position, ..fixtures::setup() });
        let (x, y) = screen.runtime.find("write").unwrap();
        screen.runtime.secondary_down(x, y);
        screen.runtime.secondary_up(x, y);
        screen.runtime.frame(1.0 / 60.0);
        let ([_, top, _, _], alpha) = screen.runtime.presented("menu").unwrap();
        assert_eq!(top > y, position == Position::TopCenter);
        assert!(alpha < 1.0);
        let (x, y) = screen.runtime.find("menu-talk").unwrap();
        screen.runtime.pointer_down(x, y);
        screen.runtime.pointer_up(x, y);
        screen.runtime.frame(0.0);
        assert!(matches!(screen.order(), Order::ToggleVoice));
    }
}

fn downloading(value: f32) -> SetupView {
    let mut setup = fixtures::setup();
    setup.voices[0].is_ready = false;
    setup.download = cg_ui::setup::Download::Running(value);
    setup
}

#[test]
fn progress_is_present_only_during_a_download() {
    for page in [Page::Welcome, Page::Access] {
        let mut screen = Screen::new(fixtures::on(page), downloading(0.0));
        if page == Page::Welcome {
            screen.click("Voice");
        }
        assert!(screen.has("voice-progress"));
        assert!(!screen.has("voice-fill-small"));
        screen.runtime.update(|bar, tx| bar.show_setup(downloading(0.25), tx));
        screen.runtime.update(|bar, tx| assert!(bar.poll(tx.clock() + 0.05, tx)));
        screen.runtime.frame(1.0 / 60.0);
        assert!(screen.has("voice-fill-small"));
        screen.runtime.update(|bar, tx| bar.show_setup(downloading(0.8), tx));
        screen.click("cancel-download");
        assert!(matches!(screen.setup_order(), SetupOrder::CancelDownload));
        for download in [cg_ui::setup::Download::None, cg_ui::setup::Download::Failed("Offline".into())] {
            screen.set_up(SetupView { download, ..downloading(0.0) });
            assert!(!screen.has("voice-progress"));
        }
    }
}

#[test]
fn only_a_completed_first_run_download_acknowledges_readiness() {
    let mut screen = Screen::new(fixtures::on(Page::Welcome), downloading(0.8));
    screen.click("Voice");
    assert!(screen.has("voice-picture"));
    screen.runtime.update(|bar, tx| bar.show_setup(fixtures::setup(), tx));
    screen.runtime.frame(1.0 / 60.0);
    assert!(screen.has("voice-ready") && !screen.has("voice-progress"));
    screen.click("start");
    assert!(matches!(screen.setup_order(), SetupOrder::Finish));
    assert!(matches!(screen.order(), Order::Close));
    let mut installed = Screen::new(fixtures::on(Page::Welcome), fixtures::setup());
    installed.click("Voice");
    assert!(!installed.has("voice-ready"));
}

#[test]
fn progress_limits_invalid_reports_and_skips_motion_when_requested() {
    let mut screen = Screen::new(fixtures::on(Page::Access), downloading(0.0));
    screen.runtime.set_system_reduced_motion(true);
    for (share, text, fill) in [(0.8, "80%", true), (1.2, "100%", true), (-0.5, "0%", false), (f32::NAN, "0%", false)] {
        screen.runtime.update(|bar, tx| bar.show_setup(downloading(share), tx));
        screen.runtime.frame(1.0 / 60.0);
        assert_eq!(screen.has("voice-fill-small"), fill);
        assert!(screen.runtime.elements().iter().any(|el| !el.exiting && el.text.as_deref() == Some(text)));
    }
}

#[test]
fn readiness_is_not_replayed_on_return_or_model_change() {
    let mut screen = Screen::new(fixtures::on(Page::Welcome), downloading(0.8));
    screen.click("Voice");
    screen.set_up(fixtures::setup());
    screen.click("Access");
    screen.click("Voice");
    assert!(screen.has("voice-ready"));
    screen.runtime.update(|bar, tx| bar.show_setup(fixtures::setup(), tx));
    screen.runtime.frame(1.0 / 60.0);
    assert_eq!(screen.runtime.presented("voice-ready").unwrap().1, 1.0);
    let mut screen = Screen::new(fixtures::on(Page::Welcome), downloading(0.8));
    screen.click("Voice");
    let mut other = fixtures::setup();
    other.voices[0].chosen = false;
    other.voices[1].chosen = true;
    other.voices[1].is_ready = true;
    screen.set_up(other);
    assert!(!screen.has("voice-ready"));
}

#[test]
fn the_bar_publishes_motion_changes_once() {
    let (sender, mut latest) = tokio::sync::watch::channel(true);
    let bar = Bar::new(Part::Whole, View::default(), fixtures::setup(), mpsc::unbounded_channel().0, mpsc::unbounded_channel().0)
        .with_reduced_motion(sender);
    let mut runtime = Runtime::new(bar, bar::view, AREA, Env { system_dark: true, scale: 1.0 });
    for reduced in [false, true, false] {
        runtime.set_system_reduced_motion(reduced);
        runtime.frame(1.0 / 60.0);
        assert!(latest.has_changed().unwrap());
        assert_eq!(*latest.borrow_and_update(), reduced);
        runtime.frame(1.0 / 60.0);
        assert!(!latest.has_changed().unwrap());
    }
}

#[test]
fn a_short_window_never_arms_the_ready_picture() {
    let mut screen = Screen::new(fixtures::on(Page::Welcome), downloading(0.8));
    screen.runtime.set_viewport((480.0, 320.0), 1.0);
    screen.settle();
    screen.click("Voice");
    assert!(screen.is_in_sight("cancel-download"));
    assert!(!screen.has("voice-picture"));
    screen.set_up(fixtures::setup());
    screen.runtime.set_viewport(AREA, 1.0);
    screen.settle();
    assert!(screen.has("voice-picture") && !screen.has("voice-ready"));
}

#[test]
fn press_feedback_keeps_the_original_hit_area() {
    for reduced in [false, true] {
        let mut screen = resting();
        screen.runtime.set_system_reduced_motion(reduced);
        screen.settle();
        let [x, y, w, h] = screen.element("talk").rect;
        screen.runtime.pointer_down(x + w / 2.0, y + h / 2.0);
        screen.settle();
        let held = screen.element("talk").scale;
        assert_eq!(held, if reduced { 1.0 } else { 0.97 });
        screen.runtime.pointer_up(x + 0.2, y + h / 2.0);
        screen.runtime.frame(0.0);
        assert!(matches!(screen.order(), Order::ToggleVoice));
    }
}

fn texts(screen: &Screen) -> String {
    let texts = screen.runtime.elements().into_iter().filter(|element| !element.exiting).filter_map(|element| element.text);
    texts.collect::<Vec<_>>().join("\n")
}

#[test]
fn the_voice_always_says_where_speech_goes() {
    let mut own = fixtures::with_voice("other", true);
    let own_kind = &mut own.voices.iter_mut().find(|voice| voice.id == "other").unwrap().kind;
    let VoiceKind::Service(service) = own_kind else { panic!("a service") };
    service.address = Some("http://nas:8000/v1".into());
    let cases = [
        (fixtures::setup(), "stays on this computer"),
        (fixtures::with_voice("small", false), "stays on this computer"),
        (
            fixtures::with_voice("superwhisper", true),
            "goes to Superwhisper, which keeps it in its history. It is in its cloud mode",
        ),
        (fixtures::with_voice("openai", false), "goes to https://api.openai.com/v1"),
        (fixtures::with_voice("groq", true), "goes to https://api.groq.com/openai/v1"),
        (fixtures::with_voice("other", false), "goes to the address that you enter"),
        (own, "goes to http://nas:8000/v1"),
    ];
    for (setup, destination) in cases {
        for page in [Page::Access, Page::Welcome] {
            let mut screen = Screen::new(fixtures::on(page), setup.clone());
            for step in ["Access", "Voice"].iter().take(if page == Page::Welcome { 2 } else { 0 }) {
                screen.click(step);
                assert!(texts(&screen).contains(destination), "{step}: {}", texts(&screen));
            }
            assert!(texts(&screen).contains(destination), "{page:?}: {}", texts(&screen));
        }
    }
}

#[test]
fn a_key_typed_for_one_speech_service_never_goes_to_another() {
    for page in [Page::Access, Page::Welcome] {
        let mut screen = Screen::new(fixtures::on(page), fixtures::with_voice("openai", false));
        if page == Page::Welcome {
            screen.click("Voice");
            assert!(screen.element("start").disabled);
        }
        assert!(screen.element("connect-voice").disabled);
        screen.write("voice-key", " made-up ");
        screen.set_up(fixtures::with_voice("groq", false));
        assert!(screen.element("connect-voice").disabled, "the key was for OpenAI");
        screen.set_up(fixtures::with_voice("openai", false));
        screen.click("connect-voice");
        let SetupOrder::ConnectVoice { address, model, key } = screen.setup_order() else { panic!("a connection") };
        assert_eq!((address.as_str(), model.as_str(), key.as_str()), ("", "gpt-transcribe", "made-up"));
    }
}

#[test]
fn a_server_of_ones_own_needs_an_address_but_no_key() {
    let mut screen = Screen::new(fixtures::on(Page::Access), fixtures::with_voice("other", false));
    screen.write("voice-key", "made-up");
    assert!(screen.element("connect-voice").disabled);
    screen.write("voice-address", "http://nas:8000/v1");
    screen.click("connect-voice");
    let SetupOrder::ConnectVoice { address, model, key } = screen.setup_order() else { panic!("a connection") };
    assert_eq!((address.as_str(), model.as_str(), key.as_str()), ("http://nas:8000/v1", "whisper-1", "made-up"));

    let refused =
        SetupView { voice_problem: Some("nas:8000 did not answer in time.".into()), ..fixtures::with_voice("other", false) };
    screen.set_up(refused);
    assert!(screen.has("problem"));
    screen.click("connect-voice");
    assert!(matches!(screen.setup_order(), SetupOrder::ConnectVoice { key, .. } if key == "made-up"), "it can be tried again");
}

#[test]
fn a_connected_service_can_change_its_model_or_lose_its_key() {
    let mut screen = Screen::new(fixtures::on(Page::Access), fixtures::with_voice("groq", true));
    assert!(!screen.has("voice-key") && !screen.has("use-voice-model"));
    screen.write("voice-model", "-next");
    screen.click("use-voice-model");
    let SetupOrder::UseVoiceModel(model) = screen.setup_order() else { panic!("a model") };
    assert!(model.contains("-next") && model.contains("whisper"), "{model}");

    let mut screen = Screen::new(fixtures::on(Page::Access), fixtures::with_voice("groq", true));
    screen.click("voice-disconnect");
    assert!(screen.setup_orders.try_recv().is_err(), "it asks first");
    screen.click("voice-keep");
    assert!(screen.has("voice-disconnect"));
    screen.click("voice-disconnect");
    screen.click("voice-remove");
    assert!(matches!(screen.setup_order(), SetupOrder::DisconnectVoice));
}

#[test]
fn a_question_says_why_the_spoken_answer_was_not_understood() {
    for page in [None, Some(Page::Composer)] {
        let mut screen = Screen::new(View { page, ..fixtures::confirming() }, fixtures::setup());
        assert!(!screen.has("problem"));
        screen.show(View { page, ..fixtures::unheard() });
        assert!(["reason", "problem", "allow", "cancel"].iter().all(|key| screen.is_in_sight(key)), "{page:?}");
        let (problem, allow) = (screen.element("problem").rect, screen.element("allow").rect);
        assert!(problem[1] + problem[3] <= allow[1], "{page:?}: {problem:?} {allow:?}");
    }
}

#[test]
fn every_voice_can_be_chosen_on_a_small_screen() {
    let mut screen = Screen::new(fixtures::on(Page::Access), fixtures::setup());
    screen.runtime.set_viewport((480.0, 320.0), 1.0);
    screen.settle();
    screen.click("voice-trigger");
    screen.press(Key::End);
    let last = screen.runtime.elements().into_iter().find(|element| element.text.as_deref() == Some("Other"));
    let [_, y, _, height] = last.expect("the last voice").rect;
    assert!(y >= 0.0 && y + height <= 320.0, "it has scrolled into sight: {y}");
    screen.press(Key::Enter);
    assert!(matches!(screen.setup_order(), SetupOrder::UseVoice("other")));
}

#[test]
fn the_general_settings_offer_what_can_be_done_about_updates() {
    let with = |update| Screen::new(fixtures::on(Page::General), SetupView { update, ..fixtures::setup() });
    let mut screen = with(Update::Latest);
    screen.click("check-updates");
    assert!(matches!(screen.setup_order(), SetupOrder::CheckForUpdates));
    let mut screen = with(Update::Ready { version: "9.0.0".into(), note: Some("Mind the gap.") });
    assert!(screen.has_text("Skyplane 9.0.0 is ready. Mind the gap."));
    screen.click("install-update");
    assert!(matches!(screen.setup_order(), SetupOrder::InstallUpdate));
    let screen = with(Update::Arriving { version: "9.0.0".into(), share: 0.4 });
    assert!(!screen.has("check-updates") && !screen.has("install-update"));
}

/// Goes to what a screen reader calls `name` with the keyboard, which also scrolls it into sight.
fn tab_to(screen: &mut Screen, name: &str) {
    for _ in 0..60 {
        let focused = screen.runtime.elements().into_iter().find(|element| element.focused);
        if focused.is_some_and(|element| element.accessible_name.as_deref() == Some(name)) {
            return;
        }
        screen.press(Key::Tab);
    }
    panic!("the keyboard does not get to {name}");
}

#[test]
fn an_app_is_found_by_a_part_of_its_name_and_paused() {
    let mut screen = Screen::new(fixtures::on(Page::Access), fixtures::setup());
    tab_to(&mut screen, "App to pause");
    screen.press(Key::Text("t".into()));
    assert!(screen.has("pause-org.kde.kontact") && screen.has("pause-steam") && !screen.has("pause-firefox"));
    screen.press(Key::Text("e".into()));
    assert!(!screen.has("pause-org.kde.kontact"));
    screen.press(Key::Enter);
    assert!(matches!(screen.setup_order(), SetupOrder::PauseApp(id) if id == "steam"));
    assert!(!screen.has("pause-steam"), "the field is empty again");
}

#[test]
fn a_paused_app_is_listed_and_can_be_resumed() {
    let mut screen = Screen::new(fixtures::on(Page::Access), fixtures::with_paused_apps());
    assert!(screen.is_in_sight("paused-apps"), "the list and search field are visible before scrolling");
    tab_to(&mut screen, "Resume Slack");
    assert!(screen.is_in_sight("resume-com.slack.Slack"));
    screen.press(Key::Enter);
    assert!(matches!(screen.setup_order(), SetupOrder::ResumeApp(id) if id == "com.slack.Slack"));
}
