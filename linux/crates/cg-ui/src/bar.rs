//! The bar: what it shows for the assistant's state, and what the user can do with it.

mod agents;
mod compact;
mod composer;
mod settings;
mod voice;
mod welcome;

use crate::look;
use crate::mark::{Mark, Mood, SIZE};
use crate::placement::{self, Position, RESTING, Rect};
use crate::setup::{NoteKind, SetupOrder, SetupView};
use cg_core::assistant::{ActivityKind, Microphone, Order, Page, SharingState, View};
use cg_core::models::AssistantState;
use cg_core::trace::{self, Stage};
use rune::{Cx, Drag, El, Key, KeyEvent, Phase, TextEdit, Tx, canvas, el};
use std::collections::HashMap;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;

/// How far the pointer may move in a click.
const CLICK: f32 = 5.0;
const FRAME: Duration = Duration::from_millis(16);

/// What the bar needs from the window it is in.
pub trait Window: Send {
    /// Keys go to the bar from now on, or back to where they went before.
    fn take_keys(&self, take: bool);
    fn show(&self);
    fn hide(&self);
}

pub struct Bar {
    assistant: View,
    setup: SetupView,
    /// The names of the connected screens.
    screens: Vec<String>,
    orders: UnboundedSender<Order>,
    setup_orders: UnboundedSender<SetupOrder>,
    window: Option<Box<dyn Window>>,
    /// The user hid it. It comes back once there is something to show.
    is_hidden: bool,
    /// The size of its window, which is the part of the screen without panels.
    area: (f32, f32),
    /// Where a drag has taken it. Otherwise it is where the settings say.
    dragged: Option<Dragged>,
    hovered: bool,
    menu: bool,
    mark: Mark,
    /// When the mark last moved. `None` while it is still.
    moved_at: Option<f64>,
    fields: Fields,
    welcome: welcome::Step,
    /// The user prefers to set up an agent rather than use one that was found.
    manual: bool,
}

/// What the user is typing or choosing.
#[derive(Default)]
struct Fields {
    draft: TextEdit,
    /// API keys, by the id of their service.
    keys: HashMap<String, TextEdit>,
    custom_agent: TextEdit,
    note_kind: Option<NoteKind>,
    note_name: TextEdit,
    note_text: TextEdit,
    /// The key of the open menu.
    open_select: Option<String>,
}

#[derive(Clone, Copy)]
struct Dragged {
    from: [f32; 2],
    to: [f32; 2],
    is_click: bool,
    snapped: bool,
}

/// What the bar looks like now.
enum Face<'a> {
    /// At rest.
    Launcher,
    /// Listening, working or sharing.
    Session,
    Confirmation,
    /// An instruction waits for the screen to be shared.
    Consent(&'a str),
    Notice(&'a str),
    Page(Page),
}

impl Bar {
    pub fn new(
        assistant: View,
        setup: SetupView,
        orders: UnboundedSender<Order>,
        setup_orders: UnboundedSender<SetupOrder>,
    ) -> Self {
        Self {
            assistant,
            setup,
            screens: Vec::new(),
            orders,
            setup_orders,
            window: None,
            is_hidden: false,
            area: (0.0, 0.0),
            dragged: None,
            hovered: false,
            menu: false,
            mark: Mark::default(),
            moved_at: None,
            fields: Fields::default(),
            welcome: welcome::Step::default(),
            manual: false,
        }
    }

    pub fn attach(&mut self, window: impl Window + 'static) {
        window.show();
        if self.assistant.page.is_some() {
            window.take_keys(true);
        }
        self.window = Some(Box::new(window));
    }

    // What comes in

    pub fn show(&mut self, assistant: View, tx: &mut Tx) {
        let was_resting = matches!(self.face(), Face::Launcher);
        let before = std::mem::replace(&mut self.assistant, assistant).page;
        let page = self.assistant.page;
        if was_resting && !matches!(self.face(), Face::Launcher) {
            self.reveal();
        }
        if page != before {
            self.menu = false;
            self.fields.open_select = None;
        }
        if page.is_some() != before.is_some() {
            if let Some(window) = &self.window {
                window.take_keys(page.is_some());
            }
            if page.is_none() {
                tx.blur();
                self.set_up(SetupOrder::ReturnFocus);
            }
        }
        if page == Some(Page::Composer) && before != page {
            tx.focus_when_shown(composer::FIELD, false);
        }
        self.mark.set_mood(if self.is_busy() {
            Mood::Working
        } else if self.assistant.microphone == Microphone::On {
            Mood::Listening
        } else {
            Mood::Resting
        });
        tx.animated();
        self.move_mark(tx);
    }

    pub fn show_setup(&mut self, setup: SetupView, tx: &mut Tx) {
        let before = std::mem::replace(&mut self.setup, setup);
        // A provider that has just been connected answers the first step.
        let connected = before.connecting.is_some()
            && self.setup.connecting.is_none()
            && self.setup.active().is_some()
            && self.setup.active().map(|agent| &agent.id) != before.active().map(|agent| &agent.id);
        if connected && self.welcome == welcome::Step::Agent {
            self.welcome = welcome::Step::Access;
        }
        tx.animated();
    }

    pub fn show_screens(&mut self, screens: Vec<String>) {
        self.screens = screens;
    }

    /// Puts an instruction back into the text field, unless the user has started another.
    pub fn draft(&mut self, text: String) {
        if self.fields.draft.text.trim().is_empty() {
            self.fields.draft.replace_text(text);
        }
    }

    pub fn hear(&mut self, level: f32, tx: &mut Tx) {
        self.mark.hear(level);
        self.move_mark(tx);
    }

    fn move_mark(&mut self, tx: &mut Tx) {
        if self.moved_at.is_none() {
            self.moved_at = Some(tx.clock());
            tx.wake_after(FRAME);
        }
    }

    /// Moves what moves by itself. Returns whether anything did.
    pub fn poll(&mut self, now: f64, tx: &mut Tx) -> bool {
        let Some(before) = self.moved_at else { return false };
        let is_moving = self.mark.step((now - before).clamp(0.0, 0.1) as f32);
        self.moved_at = is_moving.then_some(now);
        if is_moving {
            tx.wake_after(FRAME);
        }
        true
    }

    pub fn key(&mut self, event: &KeyEvent, _: &mut Tx) -> bool {
        if event.key != Key::Escape {
            return false;
        }
        if self.menu {
            self.close_menu();
            return true;
        }
        let closes = self.assistant.page.is_some();
        if closes {
            self.order(Order::Close);
        }
        closes
    }

    // What goes out

    fn order(&self, order: Order) {
        // The assistant is gone only while the program ends.
        let _ = self.orders.send(order);
    }

    fn set_up(&self, order: SetupOrder) {
        let _ = self.setup_orders.send(order);
    }

    fn submit(&mut self) {
        let text = self.fields.draft.text.trim().to_owned();
        if !text.is_empty() {
            self.fields.draft.replace_text("");
            self.order(Order::Submit(text));
        }
    }

    fn toggle_menu(&mut self) {
        if self.menu {
            return self.close_menu();
        }
        self.menu = true;
        // For Escape.
        if let Some(window) = &self.window {
            window.take_keys(true);
        }
    }

    fn close_menu(&mut self) {
        self.menu = false;
        if let Some(window) = &self.window {
            window.take_keys(false);
        }
        self.set_up(SetupOrder::ReturnFocus);
    }

    fn hide(&mut self) {
        self.is_hidden = true;
        if !matches!(self.face(), Face::Launcher) {
            self.order(Order::Stop);
        }
        if let Some(window) = &self.window {
            window.hide();
        }
    }

    /// Shows the bar after the user hid it.
    pub fn reveal(&mut self) {
        self.is_hidden = false;
        if let Some(window) = &self.window {
            window.show();
        }
    }

    /// The window is gone, for example with its screen. Showing it makes a new one.
    pub fn restore(&mut self) {
        if !self.is_hidden {
            self.reveal();
        }
    }

    fn move_to(&mut self, position: Position) {
        // The settings confirm it a moment later.
        self.setup.position = position;
        self.set_up(SetupOrder::MoveBar(position));
    }

    // What it looks like

    fn is_busy(&self) -> bool {
        use AssistantState as State;
        matches!(
            self.assistant.state,
            State::Thinking { .. } | State::Acting { .. } | State::Verifying | State::AwaitingConfirmation(_)
        )
    }

    /// Whether something is going on that the user can stop.
    fn is_active(&self) -> bool {
        self.is_busy() || self.assistant.microphone != Microphone::Off
    }

    fn is_sharing(&self) -> bool {
        self.assistant.sharing == SharingState::On
    }

    /// What went wrong last, until something else happens. An open page shows it in place of the notice.
    fn problem(&self) -> Option<&str> {
        let last = self.assistant.activity.last().filter(|activity| activity.kind == ActivityKind::Problem);
        last.filter(|_| !self.is_active() && self.assistant.sharing == SharingState::Off).map(|activity| activity.text.as_str())
    }

    fn needs_consent(&self) -> bool {
        self.assistant.request.is_some() && !self.is_sharing()
    }

    fn face(&self) -> Face<'_> {
        if let Some(page) = self.assistant.page {
            return Face::Page(page);
        }
        if self.assistant.confirmation.is_some() {
            return Face::Confirmation;
        }
        match &self.assistant.notice {
            Some(notice) if self.needs_consent() => Face::Consent(notice),
            Some(notice) => Face::Notice(notice),
            None if self.is_active() || self.is_sharing() => Face::Session,
            None => Face::Launcher,
        }
    }

    fn size(&self) -> (f32, f32) {
        match self.face() {
            Face::Launcher => RESTING,
            Face::Session => (146.0, 44.0),
            Face::Confirmation => (524.0, 124.0),
            Face::Consent(_) => (344.0, 76.0),
            Face::Notice(_) => (414.0, 76.0),
            Face::Page(Page::Welcome) => (544.0, 348.0),
            Face::Page(_) if self.assistant.confirmation.is_some() => (544.0, 212.0),
            Face::Page(Page::Composer) => (544.0, composer::height(self)),
            Face::Page(_) => (544.0, 328.0),
        }
    }

    fn corner(&self, area: (f32, f32)) -> [f32; 2] {
        self.dragged.map_or_else(|| self.setup.position.corner(area), |dragged| dragged.to)
    }

    /// The size of the window the bar is in, and the place of the bar there.
    pub fn place(&self) -> ((f32, f32), Option<Rect>) {
        (self.area, (!self.is_hidden).then(|| self.frame(self.area)))
    }

    fn frame(&self, area: (f32, f32)) -> Rect {
        placement::frame(self.corner(area), self.size(), area)
    }

    // Dragging

    fn drag(&mut self, drag: &Drag, area: (f32, f32), click: fn(&mut Self), tx: &mut Tx) {
        if drag.phase == Phase::Down {
            let from = self.corner(area);
            self.dragged = Some(Dragged { from, to: from, is_click: true, snapped: false });
            return;
        }
        let Some(mut dragged) = self.dragged else { return };
        dragged.is_click &= drag.dx.abs() <= CLICK && drag.dy.abs() <= CLICK;
        if !dragged.is_click {
            (dragged.to, dragged.snapped) = placement::drag([dragged.from[0] + drag.dx, dragged.from[1] + drag.dy], area);
            tx.instant();
        }
        self.dragged = Some(dragged);
        if drag.phase == Phase::Up {
            self.dragged = None;
            match (drag.cancelled(), dragged.is_click) {
                (true, _) => {}
                (false, true) => click(self),
                (false, false) => self.move_to(Position::at(dragged.to, area)),
            }
        }
    }
}

/// Lets the user drag the bar by `element`, or click it.
fn grip(element: El, area: (f32, f32), click: fn(&mut Bar)) -> El {
    element.on_drag(move |bar: &mut Bar, drag, tx| bar.drag(drag, area, click, tx))
}

pub fn view(bar: &Bar, cx: &mut Cx<Bar>) -> El {
    trace::mark(Stage::BarRepainted);
    let area = cx.window_size();
    let place = bar.frame(area);
    let mut menus = Vec::new();
    let (content, radius) = match bar.face() {
        Face::Page(page) => (page_view(bar, page, area, &mut menus), 30.0),
        Face::Launcher | Face::Session => (compact::view(bar, area), place.h / 2.0),
        _ => (compact::view(bar, area), 26.0),
    };
    let is_snapped = bar.dragged.is_some_and(|dragged| dragged.snapped && !dragged.is_click);
    let island = look::card(radius)
        .key("bar")
        .role("group")
        .label("Cloudglide")
        .hit()
        .absolute(place.x, place.y)
        .size(place.w, place.h)
        .border(1.0, look::white(if is_snapped { 0.5 } else { 0.13 }))
        .clip_rounded(radius)
        .motion(look::RESIZE)
        .on_hover_change(|bar: &mut Bar, hovered, _| bar.hovered = hovered)
        .child(content);
    let mut root = el()
        .w_full()
        .h_full()
        .on_layout_tx(|bar: &mut Bar, [_, _, w, h], tx| {
            bar.area = (w, h);
            tx.live_only();
        })
        .child(island);
    if matches!(bar.face(), Face::Session) && bar.is_busy() {
        root = root.child(working_mark(bar, place, area));
    }
    if matches!(bar.face(), Face::Launcher) && bar.hovered && bar.dragged.is_none() && !bar.menu {
        root = root.child(compact::hide_button(place));
    }
    if bar.menu {
        root = root.hit().on_press(Bar::close_menu).child(compact::menu(bar, place, area));
    }
    // An open menu takes clicks everywhere: one beside it closes it.
    if bar.fields.open_select.is_some() {
        root = root.hit();
    }
    rune_kit::root(root, menus)
}

fn page_view(bar: &Bar, page: Page, area: (f32, f32), menus: &mut Vec<El>) -> El {
    match page {
        Page::Welcome => welcome::view(bar, area, menus),
        _ if bar.assistant.confirmation.is_some() => compact::confirmation_page(bar),
        Page::Composer => composer::view(bar, area),
        Page::Agent | Page::General | Page::Access | Page::Memory => settings::view(bar, page, area, menus),
    }
}

/// The turning ring beside the bar, on the side where there is room.
fn working_mark(bar: &Bar, place: Rect, area: (f32, f32)) -> El {
    let y = if placement::opens_down(bar.corner(area), area) { place.bottom() + 8.0 } else { place.y - SIZE - 8.0 };
    look::card(SIZE / 2.0)
        .key("working")
        .absolute(place.middle()[0] - SIZE / 2.0, y)
        .size(SIZE, SIZE)
        .a11y_hidden()
        .child(moving_mark(bar))
}

fn moving_mark(bar: &Bar) -> El {
    canvas(bar.mark.shape(look::white(1.0))).key("mark").size(SIZE, SIZE).a11y_hidden()
}
