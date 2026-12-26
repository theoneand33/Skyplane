//! The bar: what it shows for the assistant's state, and what the user can do with it.

mod agents;
mod compact;
mod composer;
mod history;
mod paused;
mod pinned;
mod settings;
mod shortcuts;
mod voice;
mod welcome;

use crate::look;
use crate::mark::{Mark, Mood, SIZE};
use crate::placement::{self, EDGE, Position, RESTING, Rect};
use crate::setup::{AgentStatus, Download, NoteKind, SetupOrder, SetupView};
use cg_core::assistant::{ActivityKind, Confirmation, Microphone, Order, Page, SharingState, View};
use cg_core::models::AssistantState;
use cg_core::trace::{self, Stage};
use cg_core::vocabulary::Word;
use rune::{Chord, ChordKey, ChordMod, Cx, Drag, El, Key, KeyEvent, LiveRegion, Phase, Spring, TextEdit, Tx, canvas, el};
use std::collections::HashMap;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;

/// How far the pointer may move in a click.
const CLICK: f32 = 5.0;
pub const PAGE_WIDTH: f32 = 544.0;
const WELCOME_HEIGHT: f32 = 348.0;
/// The same for all settings, so that the tabs stay where they are.
const SETTINGS_HEIGHT: f32 = 364.0;
/// The space between the edges of a page and what is on it.
const PAGE_PADDING: f32 = 20.0;
/// The most a large system text enlarges the bar. Beyond it a page would not fit a laptop's screen.
const MOST_ZOOM: f32 = 2.0;
/// How long the desktop may take to give the keys to a page.
const KEYS_LIMIT: Duration = Duration::from_millis(150);
/// How long the pointer is away before a page gives back the keys. When Sway gives them, it takes them away
/// for a moment first, and for that time the pointer counts as gone.
const AWAY: Duration = Duration::from_millis(100);

/// How long the pointer rests on the minimal bar before it opens. A pointer that only passes does not
/// open it, and neither does a tap, which would then miss what it began on.
const PEEK: Duration = Duration::from_millis(40);

/// Answer a confirmation. The first is Command and Return on macOS.
const ALLOW: Chord = Chord::new(ChordKey::Enter).with(ChordMod::Primary);
const DENY: Chord = Chord::new(ChordKey::Escape);
/// A confirmation takes the keys while the user may be typing elsewhere. What they press this soon after it
/// appeared was not meant for it, so it answers nothing.
const UNREAD: Duration = Duration::from_millis(500);

/// A text keeps this much height on the smallest screen.
const LEAST_TEXT: f32 = 32.0;

/// What a [`Bar`] shows. One window can be all of it where the desktop lets a bar take the keys.
/// Elsewhere two share the work, and exactly one of them is visible.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Whole,
    /// Everything but the pages.
    Compact,
    /// Only the pages, in a window that has their size and that the desktop places.
    Page,
}

/// What the bar needs from the window it is in.
pub trait Window: Send {
    /// Keys go to the bar from now on, or back to where they went before.
    fn take_keys(&self, take: bool);
    fn show(&self);
    fn hide(&self);
    /// Whether nothing else gets a key while the bar has them.
    fn keeps_keys(&self) -> bool;
    /// Shows it as a new one that takes the keys. Labwc gives them to a bar only when it appears or is
    /// clicked.
    fn renew(&self);
    fn resize(&self, size: (f32, f32));
}

pub struct Bar {
    reduced_motion: Option<tokio::sync::watch::Sender<bool>>,
    part: Part,
    assistant: View,
    setup: SetupView,
    /// The names of the connected screens.
    screens: Vec<String>,
    orders: UnboundedSender<Order>,
    setup_orders: UnboundedSender<SetupOrder>,
    window: Option<Box<dyn Window>>,
    has_keys: bool,
    /// When the keys should have come.
    keys_due: Option<f64>,
    /// When the keys go back, because the pointer is elsewhere.
    leaves_at: Option<f64>,
    /// Where the pointer was last seen over the bar, in the window.
    pointer: [f32; 2],
    /// Whether a smaller page left the place under the pointer. That it is gone from the bar then does not
    /// mean that the user went elsewhere.
    shrank: bool,
    /// When the confirmation was first there in a [`Bar::poll`].
    asked_at: Option<f64>,
    /// It has been there for [`UNREAD`].
    takes_answers: bool,
    /// The confirmation that the user has allowed with keys they still hold.
    allowing: Option<String>,
    /// The user hid it. It comes back once there is something to show.
    is_hidden: bool,
    /// The size of its window, which is the part of the screen without panels.
    /// In points of the bar, which are larger than those of the window by `zoom`.
    area: (f32, f32),
    /// How much larger than drawn here everything is, because the user reads larger text.
    zoom: f32,
    /// Where a drag has taken it. Otherwise it is where the settings say.
    dragged: Option<Dragged>,
    hovered: bool,
    menu: bool,
    mark: Mark,
    progress: voice::Progress,
    voice_ready: bool,
    ready_pending: bool,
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
    /// Whether the user was writing something else when the instruction that waits for the screen came.
    is_unrelated: bool,
    /// API keys, by the id of their service.
    keys: HashMap<String, TextEdit>,
    custom_agent: TextEdit,
    /// The address of the user's own speech server.
    voice_address: TextEdit,
    /// The model of the chosen speech service.
    voice_model: TextEdit,
    note_kind: Option<NoteKind>,
    note_name: TextEdit,
    note_text: TextEdit,
    /// Whether the user has asked to save the note, and it is not known yet how that went.
    is_saving_note: bool,
    recorders: shortcuts::Recorders,
    /// The name of an application to pause.
    paused_app: TextEdit,
    /// The key of the open menu.
    open_select: Option<String>,
    /// The service whose key the user is about to remove.
    removing: Option<String>,
    /// The user is asked whether to delete the history.
    clearing_history: bool,
}

#[derive(Clone, Copy)]
struct Dragged {
    from: [f32; 2],
    to: [f32; 2],
    /// It has gone too far for a click.
    has_moved: bool,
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
        part: Part,
        assistant: View,
        setup: SetupView,
        orders: UnboundedSender<Order>,
        setup_orders: UnboundedSender<SetupOrder>,
    ) -> Self {
        let progress = voice::Progress::new(&setup);
        let mut fields = Fields::default();
        fields.show_voice_model(&SetupView::default(), &setup);
        Self {
            part,
            assistant,
            setup,
            screens: Vec::new(),
            orders,
            setup_orders,
            window: None,
            has_keys: false,
            leaves_at: None,
            pointer: [0.0; 2],
            shrank: false,
            keys_due: None,
            asked_at: None,
            takes_answers: false,
            allowing: None,
            is_hidden: false,
            area: (0.0, 0.0),
            zoom: 1.0,
            dragged: None,
            hovered: false,
            menu: false,
            mark: Mark::default(),
            progress,
            voice_ready: false,
            ready_pending: false,
            reduced_motion: None,
            moved_at: None,
            fields,
            welcome: welcome::Step::default(),
            manual: false,
        }
    }

    pub fn with_reduced_motion(mut self, motion: tokio::sync::watch::Sender<bool>) -> Self {
        self.reduced_motion = Some(motion);
        self
    }

    pub fn attach(&mut self, window: impl Window + 'static) {
        self.window = Some(Box::new(window));
        self.update_window();
        if self.needs_keys(&self.assistant) {
            self.take_keys(true);
        }
    }

    /// Whether its window is to be seen.
    fn is_visible(&self) -> bool {
        let has_part = match self.part {
            Part::Whole => true,
            Part::Compact => self.assistant.page.is_none(),
            Part::Page => self.assistant.page.is_some(),
        };
        has_part && !self.is_hidden
    }

    fn update_window(&self) {
        let Some(window) = &self.window else { return };
        if !self.is_visible() {
            return window.hide();
        }
        self.fit_window();
        window.show();
    }

    /// The window of a page has its size.
    fn fit_window(&self) {
        if let (Part::Page, true, Some(window)) = (self.part, self.is_visible(), &self.window) {
            let (w, h) = self.size();
            window.resize((w * self.zoom, h * self.zoom));
        }
    }

    /// Whether `view` has something for the keyboard. A confirmation without a page is on the compact bar,
    /// which can take the keys only where it is all one window.
    fn needs_keys(&self, view: &View) -> bool {
        view.page.is_some() || (view.confirmation.is_some() && self.part == Part::Whole)
    }

    fn take_keys(&mut self, take: bool) {
        self.leaves_at = None;
        if let Some(window) = &self.window {
            window.take_keys(take);
        }
    }

    // What comes in

    pub fn show(&mut self, assistant: View, tx: &mut Tx) {
        let was_resting = self.is_resting();
        let previous = std::mem::replace(&mut self.assistant, assistant);
        if self.assistant.request != previous.request {
            let draft = self.fields.draft.text.trim();
            self.fields.is_unrelated =
                !draft.is_empty() && self.assistant.request.as_ref().is_some_and(|request| request.trim() != draft);
        }
        let before = previous.page;
        let page = self.assistant.page;
        // On two windows a page also changes which of them is seen.
        let turns = self.part != Part::Whole && page.is_some() != before.is_some();
        if was_resting && !self.is_resting() {
            self.reveal(tx);
        } else if turns {
            self.update_window();
        }
        if turns {
            self.hovered = false;
        }
        let asks_anew = self.assistant.confirmation.is_some() && confirmation_id(&self.assistant) != confirmation_id(&previous);
        // A page that comes back with the same question takes the keys from something else once more.
        let comes_back = self.assistant.confirmation.is_some() && self.needs_keys(&self.assistant) && !self.needs_keys(&previous);
        if asks_anew || comes_back {
            // Not the time of `tx`, which is that of the last poll and can be long ago.
            (self.asked_at, self.takes_answers) = (None, false);
            tx.wake_after(look::FRAME);
        }
        if page != before {
            self.shrank = self.hovered && self.place().1.is_some_and(|place| !place.contains(self.pointer));
        }
        if page != before || asks_anew {
            self.menu = false;
            self.fields.open_select = None;
            self.fields.removing = None;
            self.fields.clearing_history = false;
            if self.fields.recorders.stop() {
                self.set_up(SetupOrder::KeepShortcuts);
            }
        }
        if page.is_none() && before.is_some() {
            // A key that was not saved does not stay behind.
            self.fields.keys.clear();
        }
        let needs_keys = self.needs_keys(&self.assistant);
        // They may have gone elsewhere while a page is open.
        let calls_back = asks_anew && needs_keys && !self.has_keys;
        if needs_keys != self.needs_keys(&previous) || calls_back {
            self.take_keys(needs_keys);
            let waits = self.part == Part::Whole && needs_keys && !self.has_keys;
            self.keys_due = waits.then(|| tx.clock() + KEYS_LIMIT.as_secs_f64());
            if waits {
                tx.wake_after(KEYS_LIMIT);
            }
            if !needs_keys {
                tx.blur();
                if self.part != Part::Compact {
                    self.set_up(SetupOrder::ReturnFocus);
                }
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
        if (page == Some(Page::Composer) && before.is_none())
            || (before == Some(Page::Composer)
                && page.is_none()
                && previous.keyboard_composer_closes != self.assistant.keyboard_composer_closes)
        {
            tx.instant();
        }
        self.move_mark(tx);
        self.announce(&previous, tx);
    }

    /// Tells a screen reader what has appeared since `before`.
    fn announce(&self, before: &View, tx: &mut Tx) {
        // The other window says it.
        if !self.is_visible() {
            return;
        }
        let now = &self.assistant;
        if let Some(confirmation) = now.confirmation.as_ref().filter(|_| confirmation_id(now) != confirmation_id(before)) {
            return tx.announce(compact::question(confirmation), LiveRegion::Assertive);
        }
        let reply = |view: &View| {
            let last = view.activity.iter().rfind(|activity| activity.kind == ActivityKind::Reply);
            last.map(|activity| activity.text.clone())
        };
        if let Some(reply) = reply(now).filter(|now| Some(now) != reply(before).as_ref()) {
            tx.announce(reply, LiveRegion::Polite);
        }
        let news = match &now.notice {
            // What was watched for is an answer as well, and is said once.
            Some(notice) if now.page.is_none() && now.notice != before.notice && reply(now).as_ref() != Some(notice) => {
                Some(notice.as_str())
            }
            _ if now.page.is_some() && now.activity.last() != before.activity.last() => self.problem(),
            _ => None,
        };
        if let Some(news) = news {
            tx.announce(news, LiveRegion::Polite);
        }
    }

    fn hover(&mut self, hovered: bool, tx: &mut Tx) {
        self.hovered = hovered;
        tx.animated();
        if std::mem::take(&mut self.shrank) && !hovered {
            return;
        }
        // The user may have to type elsewhere meanwhile, for example to sign in to an agent.
        if self.needs_keys(&self.assistant) && self.window.as_ref().is_some_and(|window| window.keeps_keys()) {
            if !hovered {
                self.leaves_at = Some(tx.clock() + AWAY.as_secs_f64());
                tx.wake_after(AWAY);
            } else if self.leaves_at.take().is_none() {
                self.take_keys(true);
            }
        }
    }

    pub fn show_setup(&mut self, setup: SetupView, tx: &mut Tx) {
        let before = std::mem::replace(&mut self.setup, setup);
        let continuing =
            matches!(before.download, Download::Running(_)) && before.voice().map(|v| v.id) == self.setup.voice().map(|v| v.id);
        if !self.voice_ready
            && continuing
            && self.is_visible()
            && self.assistant.page == Some(Page::Welcome)
            && self.welcome == welcome::Step::Voice
            && welcome::has_picture(self.area)
            && self.setup.active().is_some()
            && !before.has_voice()
            && self.setup.has_voice()
            && matches!(self.setup.download, Download::None)
        {
            self.voice_ready = true;
            self.ready_pending = true;
        }
        if let Download::Running(value) = self.setup.download {
            self.progress.update(value, continuing && self.shows_progress(), tx);
        }
        // A provider that has just been connected answers the first step.
        let connected = before.connecting.is_some()
            && self.setup.connecting.is_none()
            && self.setup.active().is_some()
            && self.setup.active().map(|agent| &agent.id) != before.active().map(|agent| &agent.id);
        if connected && self.welcome == welcome::Step::Agent {
            self.welcome = welcome::Step::Access;
        }
        if before.voice().map(|voice| voice.id) != self.setup.voice().map(|voice| voice.id) {
            self.fields.removing = None;
        }
        self.fields.show_voice_model(&before, &self.setup);
        self.forget_saved();
        if self.assistant.page.is_some() && self.is_visible() {
            self.announce_setup(&before, tx);
        }
        tx.animated();
    }

    /// Clears what the user typed once it is saved. Until then they can correct it.
    fn forget_saved(&mut self) {
        let has_service = self.setup.has_voice() && voice::service_model(&self.setup).is_some();
        let voice_key = self.setup.voice().filter(|_| has_service).map(|voice| voice::key_id(voice.id));
        let is_saved = |id: &String| {
            Some(id) == voice_key.as_ref()
                || (has_service && id == voice::REMOVING)
                || self.setup.agents.iter().any(|agent| agent.id == *id && agent.status == AgentStatus::Ready)
        };
        self.fields.keys.retain(|id, _| !is_saved(id));
        // A key that is gone by itself needs no question any more.
        self.fields.removing = self.fields.removing.take().filter(is_saved);
        if !std::mem::take(&mut self.fields.is_saving_note) {
            return;
        }
        let (kind, name, text) = self.fields.note();
        // A word is kept in its own form.
        let (name, text) = match Word::new(&name, &text) {
            Ok(word) if kind == NoteKind::Word => (word.text, word.heard.join(", ")),
            _ => (name, text),
        };
        if self.setup.notes.iter().any(|note| kind.holds(note) && note.key == name && note.content == text) {
            self.fields.note_name.replace_text("");
            self.fields.note_text.replace_text("");
        } else {
            // Other news can come first.
            self.fields.is_saving_note = self.setup.note_problem.is_none();
        }
    }

    fn announce_setup(&self, before: &SetupView, tx: &mut Tx) {
        let failure = |setup: &SetupView| match &setup.download {
            Download::Failed(message) => Some(message.clone()),
            Download::None | Download::Running(_) => None,
        };
        let deleted = |setup: &SetupView| settings::deleted(&setup.forgotten);
        let now = &self.setup;
        let news = [
            (now.message.clone(), before.message.clone()),
            (now.note_problem.clone(), before.note_problem.clone()),
            (now.shortcut_problem.clone(), before.shortcut_problem.clone()),
            (failure(now), failure(before)),
            (now.voice_problem.clone(), before.voice_problem.clone()),
            (deleted(now), deleted(before)),
        ];
        for text in news.into_iter().filter(|(now, before)| now != before).filter_map(|(now, _)| now) {
            tx.announce(text, LiveRegion::Polite);
        }
    }

    pub fn show_screens(&mut self, screens: Vec<String>) {
        self.screens = screens;
    }

    /// Puts an instruction back into the text field, unless the user has started another.
    pub fn draft(&mut self, text: String) {
        if self.fields.draft.text.trim().is_empty() {
            self.fields.draft.replace_text(text);
            self.fields.is_unrelated = false;
        }
    }

    /// Adds what was heard to the text field.
    pub fn heard(&mut self, text: &str) {
        let draft = [self.fields.draft.text.trim(), text].join(" ").trim().to_owned();
        self.fields.draft.replace_text(draft);
    }

    /// Takes an instruction that is carried out after all from the text field, unless the user has changed it.
    pub fn sent(&mut self, text: &str) {
        if self.fields.draft.text.trim() == text.trim() {
            self.fields.draft.replace_text("");
            self.fields.is_unrelated = false;
        }
    }

    pub fn hear(&mut self, level: f32, tx: &mut Tx) {
        self.mark.hear(level);
        self.move_mark(tx);
    }

    fn shows_progress(&self) -> bool {
        self.is_visible()
            && matches!(self.setup.download, Download::Running(_))
            && match self.assistant.page {
                Some(Page::Access) => self.assistant.confirmation.is_none(),
                Some(Page::Welcome) => self.welcome == welcome::Step::Voice,
                _ => false,
            }
    }

    fn shows_mark(&self) -> bool {
        self.is_visible() && matches!(self.face(), Face::Session) && !self.only_watches()
    }

    fn move_mark(&mut self, tx: &mut Tx) {
        if !self.shows_mark() {
            self.moved_at = None;
            return;
        }
        if self.moved_at.is_none() {
            self.moved_at = Some(tx.clock());
            tx.wake_after(look::FRAME);
        }
    }

    /// Moves what moves by itself. Returns whether anything did.
    pub fn poll(&mut self, now: f64, tx: &mut Tx) -> bool {
        self.check_keys(now, tx);
        self.check_leaving(now, tx);
        self.check_question(now, tx);
        self.allow_once_released(tx);
        let progress = self.progress.poll(now, self.shows_progress(), tx);
        if !self.shows_mark() {
            self.moved_at = None;
        }
        let Some(before) = self.moved_at else { return progress };
        let is_moving = self.mark.step((now - before).clamp(0.0, 0.1) as f32);
        self.moved_at = is_moving.then_some(now);
        if is_moving {
            tx.wake_after(look::FRAME);
        }
        true
    }

    fn check_keys(&mut self, now: f64, tx: &mut Tx) {
        let Some(due) = self.keys_due else { return };
        if now < due {
            return tx.wake_after(Duration::from_secs_f64(due - now));
        }
        self.keys_due = None;
        if let Some(window) = &self.window
            && !self.has_keys
        {
            window.renew();
        }
    }

    fn check_leaving(&mut self, now: f64, tx: &mut Tx) {
        match self.leaves_at {
            Some(at) if now < at => tx.wake_after(Duration::from_secs_f64(at - now)),
            // An open list lies over the bar and takes the pointer from it, but still needs the keys.
            Some(_) if self.fields.open_select.is_some() => {}
            Some(_) => self.take_keys(false),
            None => {}
        }
    }

    fn check_question(&mut self, now: f64, tx: &mut Tx) {
        if self.takes_answers || self.question().is_none() {
            return;
        }
        let left = UNREAD.as_secs_f64() - (now - *self.asked_at.get_or_insert(now));
        if left > 0.0 {
            tx.wake_after(Duration::from_secs_f64(left));
        } else {
            self.takes_answers = true;
        }
    }

    /// What the user presses while they are asked. Whether it was an answer.
    fn answer_key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        let Some(id) = self.question().map(|confirmation| confirmation.request.id.clone()) else { return false };
        // Also with other keys: Control may still be held from allowing it.
        let (allows, denies) = (ALLOW.matches(event), event.key == Key::Escape);
        // A key that is still held from before answers nothing.
        if tx.key_repeat() || !self.takes_answers {
            return allows || denies;
        }
        if denies {
            self.allowing = None;
            self.order(Order::Answer { id, approved: false });
        } else if allows {
            self.allowing = Some(id);
            self.allow_once_released(tx);
        }
        allows || denies
    }

    /// The action follows at once, and a key that the user still holds would turn its click or its text into
    /// something else. So the answer waits until they let go.
    fn allow_once_released(&mut self, tx: &mut Tx) {
        if self.allowing.is_none() {
            return;
        }
        if !tx.mods().is_empty() {
            return tx.wake_after(look::FRAME);
        }
        if let Some(id) = self.allowing.take().filter(|id| confirmation_id(&self.assistant) == Some(id)) {
            self.order(Order::Answer { id, approved: true });
        }
    }

    pub fn key(&mut self, event: &KeyEvent, tx: &mut Tx) -> bool {
        if self.answer_key(event, tx) {
            return true;
        }
        if event.key != Key::Escape {
            return false;
        }
        if self.menu {
            self.close_menu();
            return true;
        }
        if self.assistant.page == Some(Page::Composer) {
            self.order(Order::CloseFromKeyboard);
            return true;
        }
        self.close_page()
    }

    /// Whether there was one.
    pub fn close_page(&mut self) -> bool {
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

    fn toggle_menu(&mut self, tx: &mut Tx) {
        if self.menu {
            return self.close_menu();
        }
        self.menu = true;
        tx.animated();
        self.take_keys(true);
        tx.focus_when_shown(compact::FIRST_ITEM, false);
    }

    fn close_menu(&mut self) {
        self.menu = false;
        self.take_keys(false);
        self.set_up(SetupOrder::ReturnFocus);
    }

    fn hide(&mut self) {
        self.is_hidden = true;
        // The pointer is not over it when it comes back.
        self.hovered = false;
        self.moved_at = None;
        if !self.is_resting() {
            self.order(Order::Stop);
        }
        self.update_window();
    }

    /// Shows the bar after the user hid it.
    pub fn reveal(&mut self, tx: &mut Tx) {
        self.is_hidden = false;
        self.move_mark(tx);
        self.update_window();
    }

    /// The window is gone, for example with its screen. Showing it makes a new one.
    pub fn restore(&mut self) {
        if !self.is_hidden {
            self.update_window();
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

    /// Whether nothing goes on but looks at the screen in the background.
    fn only_watches(&self) -> bool {
        !self.is_active() && !self.assistant.watches.is_empty()
    }

    /// Whether there is nothing that the user has to see.
    fn is_resting(&self) -> bool {
        match self.face() {
            Face::Launcher => true,
            Face::Session => self.only_watches(),
            _ => false,
        }
    }

    fn is_sharing(&self) -> bool {
        self.assistant.sharing == SharingState::On
    }

    /// What went wrong last, until something else happens. An open page shows it in place of the notice.
    fn problem(&self) -> Option<&str> {
        let last = self.assistant.activity.last().filter(|activity| activity.kind == ActivityKind::Problem);
        // While listening goes on it is shown for as long as the notice.
        let is_shown = match self.assistant.sharing {
            SharingState::Off if !self.is_active() => true,
            SharingState::Off | SharingState::On => self.assistant.notice.is_some(),
            SharingState::Asking => false,
        };
        last.filter(|_| is_shown).map(|activity| activity.text.as_str())
    }

    fn needs_consent(&self) -> bool {
        self.assistant.request.is_some() && !self.is_sharing()
    }

    /// What the notice offers to do about the instruction it is on.
    fn offer(&self) -> Option<compact::Offer> {
        let has_rest = self.assistant.offers_to_continue && self.assistant.unfinished.is_some();
        match (self.assistant.offers_to_retry, has_rest) {
            _ if self.needs_consent() => None,
            (true, true) => Some(compact::Offer::RetryRest),
            (true, false) => Some(compact::Offer::Retry),
            (false, true) => Some(compact::Offer::Continue),
            (false, false) => None,
        }
    }

    /// The confirmation the user sees. The first-run setup does not show it.
    fn question(&self) -> Option<&Confirmation> {
        self.assistant.confirmation.as_ref().filter(|_| self.assistant.page != Some(Page::Welcome))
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

    /// Whether only the mark is to be seen: at rest in minimal mode, while nobody uses the bar.
    fn is_minimal(&self) -> bool {
        // The resting bar is what follows a drag. Touch drags without hovering first.
        let is_dragged = self.dragged.is_some_and(|dragged| dragged.has_moved);
        self.setup.minimal && matches!(self.face(), Face::Launcher) && !self.hovered && !self.menu && !is_dragged
    }

    /// The width of a page. A screen, or the window the desktop gave it, can be narrower.
    fn page_width(&self) -> f32 {
        let margins = if self.part == Part::Page { 0.0 } else { 2.0 * EDGE };
        // Its window has no size before it is shown.
        if self.area.0 > 0.0 { PAGE_WIDTH.min(self.area.0 - margins) } else { PAGE_WIDTH }
    }

    /// The width of what is on a page.
    fn page_content(&self) -> f32 {
        self.page_width() - 2.0 * PAGE_PADDING
    }

    /// How high a text may get that would like `most`, next to `others` of other things.
    fn room(&self, most: f32, others: f32) -> f32 {
        // The window of a page takes the size of the page, so its own size says nothing.
        if self.part == Part::Page || self.area.1 <= 0.0 {
            most
        } else {
            most.min((self.area.1 - 2.0 * EDGE - others).max(LEAST_TEXT))
        }
    }

    /// The size it would like. A small screen gives it less.
    fn size(&self) -> (f32, f32) {
        match self.face() {
            Face::Launcher => RESTING,
            Face::Session => (146.0, 44.0),
            Face::Confirmation => compact::confirmation_size(self),
            Face::Consent(text) => compact::notice_size(self, compact::CONSENT, text),
            Face::Notice(text) => compact::notice_size(self, compact::NOTICE, text),
            Face::Page(Page::Welcome) => (PAGE_WIDTH, WELCOME_HEIGHT),
            Face::Page(_) if self.assistant.confirmation.is_some() => (PAGE_WIDTH, compact::confirmation_page_height(self)),
            Face::Page(Page::Composer) => (PAGE_WIDTH, composer::height(self)),
            Face::Page(_) => (PAGE_WIDTH, SETTINGS_HEIGHT),
        }
    }

    fn corner(&self, area: (f32, f32)) -> [f32; 2] {
        self.dragged.map_or_else(|| self.setup.position.corner(area), |dragged| dragged.to)
    }

    /// The size of the window the bar is in, and the place of the bar there.
    pub fn place(&self) -> ((f32, f32), Option<Rect>) {
        let area = (self.area.0 * self.zoom, self.area.1 * self.zoom);
        (area, self.is_visible().then(|| self.frame(self.area).scaled(self.zoom)))
    }

    /// How much larger than usual the user reads text.
    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    fn frame(&self, area: (f32, f32)) -> Rect {
        let (w, h) = self.size();
        match self.part {
            Part::Page => Rect { x: 0.0, y: 0.0, w: w.min(area.0), h: h.min(area.1) },
            Part::Whole | Part::Compact if self.is_minimal() => placement::minimal_frame(self.corner(area), area),
            Part::Whole | Part::Compact => placement::frame(self.corner(area), (w, h), area),
        }
    }

    // Dragging

    fn drag(&mut self, drag: &Drag, area: (f32, f32), tx: &mut Tx) {
        if drag.phase == Phase::Down {
            let from = self.corner(area);
            self.dragged = Some(Dragged { from, to: from, has_moved: false, snapped: false });
            return;
        }
        let Some(mut dragged) = self.dragged else { return };
        dragged.has_moved |= drag.dx.abs() > CLICK || drag.dy.abs() > CLICK;
        if dragged.has_moved {
            (dragged.to, dragged.snapped) = placement::drag([dragged.from[0] + drag.dx, dragged.from[1] + drag.dy], area);
            tx.instant();
        }
        self.dragged = Some(dragged);
        if drag.phase == Phase::Up {
            self.dragged = None;
            if dragged.has_moved && !drag.cancelled() {
                self.move_to(Position::at(dragged.to, area));
            }
        }
    }
}

fn confirmation_id(view: &View) -> Option<&String> {
    view.confirmation.as_ref().map(|confirmation| &confirmation.request.id)
}

/// Lets the user drag the bar by `element`. A press that stays within [`CLICK`] is still a click.
fn grip(element: El, area: (f32, f32)) -> El {
    element.click_slop(CLICK).on_drag(move |bar: &mut Bar, drag, tx| bar.drag(drag, area, tx))
}

/// Lets the user drag a page by `element`.
fn handle(bar: &Bar, element: El, area: (f32, f32)) -> El {
    // The desktop moves an ordinary window.
    if bar.part == Part::Page { element.hit().window_drag() } else { grip(element, area) }
}

pub fn view(bar: &Bar, cx: &mut Cx<Bar>) -> El {
    trace::mark(Stage::BarRepainted);
    // A text size alone would break lines and rows that are made for each other.
    let zoom = cx.system_text_scale().clamp(1.0, MOST_ZOOM);
    cx.zoom(zoom);
    // As everywhere on Linux. Otherwise only the space bar presses a button.
    cx.press_on_return();
    let area = cx.window_size();
    let is_still = cx.is_reduced_motion();
    if let Some(motion) = &bar.reduced_motion {
        motion.send_if_modified(|last| std::mem::replace(last, is_still) != is_still);
    }
    let place = bar.frame(area);
    let mut menus = Vec::new();
    let (content, radius) = match bar.face() {
        Face::Page(page) => (page_view(bar, page, area, &mut menus, is_still), 30.0),
        Face::Launcher | Face::Session => (compact::view(bar, area, is_still), place.h / 2.0),
        _ => (compact::view(bar, area, is_still), 26.0),
    };
    let is_snapped = bar.dragged.is_some_and(|dragged| dragged.snapped && dragged.has_moved);
    let island = look::card(radius)
        .key("bar")
        .role("group")
        .label("Skyplane")
        .hit()
        .absolute(place.x, place.y)
        .size(place.w, place.h)
        .border(1.0, look::white(if is_snapped { 0.5 } else { 0.13 }))
        .clip_rounded(radius)
        // A window changes its size at once.
        .motion(if bar.part == Part::Page { Spring::NONE } else { look::RESIZE })
        .on_hover_change(|bar: &mut Bar, hovered, tx| bar.hover(hovered, tx))
        .on_pointer_move_local(|bar: &mut Bar, pointer, tx| {
            bar.pointer = [pointer.window_x, pointer.window_y];
            tx.live_only();
        })
        .hover_delays(if bar.is_minimal() { PEEK } else { Duration::ZERO }, Duration::ZERO)
        // Not to the size reported here: it can be that of the page before.
        .on_layout_tx(|bar: &mut Bar, _, _| bar.fit_window())
        .child(content);
    let mut root = el()
        .w_full()
        .h_full()
        .on_layout_tx(move |bar: &mut Bar, [_, _, w, h], tx| {
            (bar.area, bar.zoom) = ((w, h), zoom);
            tx.live_only();
        })
        .child(island);
    if bar.shows_mark() {
        root = root.child(session_mark(bar, place, area, is_still));
    }
    if matches!(bar.face(), Face::Launcher) && bar.hovered && bar.dragged.is_none() && !bar.menu {
        root = root.child(compact::hide_button(place));
    }
    if bar.menu {
        root = root.hit().child(compact::menu(bar, place, area, is_still));
    }
    // An open menu takes clicks everywhere: one beside it closes it.
    if bar.fields.open_select.is_some() {
        root = root.hit();
    }
    rune_kit::root(root, menus).on_window_focus(|bar: &mut Bar, focused, _| {
        bar.has_keys = focused;
        if !focused {
            // Nobody tells any more when the keys are let go.
            bar.allowing = None;
        }
    })
}

fn page_view(bar: &Bar, page: Page, area: (f32, f32), menus: &mut Vec<El>, is_still: bool) -> El {
    match page {
        Page::Welcome => welcome::view(bar, area, menus, is_still),
        _ if bar.assistant.confirmation.is_some() => compact::confirmation_page(bar),
        Page::Composer => composer::view(bar, area),
        Page::Agent | Page::General | Page::Access | Page::Memory | Page::History => {
            settings::view(bar, page, area, menus, is_still)
        }
    }
}

/// Keep one glyph outside the island clip as it rises or returns.
fn session_mark(bar: &Bar, place: Rect, area: (f32, f32), is_still: bool) -> El {
    let busy = bar.is_busy();
    let [x, y] = place.middle();
    let top = if !busy {
        y - SIZE / 2.0
    } else if placement::opens_down(bar.corner(area), area) {
        place.bottom() + 8.0
    } else {
        place.y - SIZE - 8.0
    };
    let disc = busy.then(|| {
        look::card(SIZE / 2.0)
            .key("working")
            .absolute(0.0, 0.0)
            .size(SIZE, SIZE)
            .transition(rune::Transition::opacity())
            .transition_motion(look::entrance(0.15), look::entrance(0.15))
    });
    el().key("session-mark")
        .absolute(x - SIZE / 2.0, top)
        .size(SIZE, SIZE)
        .a11y_hidden()
        .transition(rune::Transition::none())
        .motion(if is_still { Spring::NONE } else { look::RESIZE })
        .children(disc)
        .child(moving_mark(bar, is_still))
}

/// For a user who wants no motion, light instead of height shows how loud they are.
fn moving_mark(bar: &Bar, is_still: bool) -> El {
    let shape = if !is_still {
        bar.mark.shape(look::white(1.0))
    } else {
        let light = if bar.mark.mood() == Mood::Listening { 0.5 + 0.5 * bar.mark.loudness() } else { 1.0 };
        bar.mark.settled().shape(look::white(light))
    };
    canvas(shape).key("mark").size(SIZE, SIZE).a11y_hidden()
}
