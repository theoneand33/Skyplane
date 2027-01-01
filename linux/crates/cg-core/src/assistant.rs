//! What stands between the user and the turn engine: listening, sharing the screen, asking for
//! consent and for confirmation, and everything the interface shows about it.
//!
//! One task owns the state. The interface sends [`Order`]s, reads the [`View`] and follows the
//! [`Signal`]s; results of slower work come back as messages that carry the number of the speech or
//! turn they belong to, so late ones are dropped.

mod ahead;
mod cut_off;
mod hearing;
mod hold;
mod parts;
mod routines;
mod sharing;
mod turns;
mod vocabulary;
mod watching;

use crate::confirmation::prompt_hint;
use crate::engine::{TurnEngine, TurnResult, WatchEvent};
use crate::memory::{LogKind, MemoryStore};
use crate::models::{AssistantState, DisplayDescriptor, PendingConfirmation, Point2D, ScreenAnnotation, TurnEvent};
use crate::ports::{ModelProvider, Sharing, SharingError, SharingEvent, Voice, VoiceError, VoiceEvent};
use crate::routines::Deed;
use hearing::Hearing;
use std::future::pending;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep_until};
use tokio_util::sync::{CancellationToken, DropGuard};
use turns::Running;

const NOTICE: Duration = Duration::from_millis(5_500);
/// The same for one that offers to go on with something.
const OFFER: Duration = Duration::from_secs(15);
/// How long an instruction waits for the user to share the screen.
const REQUEST: Duration = Duration::from_secs(15);
const MAX_NOTICE_LENGTH: usize = 240;
const MAX_ACTIVITY: usize = 40;

/// What the user can ask of the assistant.
pub enum Order {
    /// Starts listening, ends the current sentence, or stops.
    ToggleVoice,
    /// The talk key went down: `ToggleVoice` if it is tapped; if it is held, all that is said until
    /// `ReleaseTalk` is one instruction.
    PressTalk {
        /// Whether the desktop is known to report the release. Without it a press acts at once.
        release_follows: bool,
    },
    /// The talk key went up.
    ReleaseTalk {
        held: Duration,
    },
    /// Ends everything: the turn, listening and sharing.
    Stop,
    Submit(String),
    /// Carries out an instruction, whatever else the user was asked. `Submit` may take it as the answer.
    Run(String),
    /// Goes on with what was cut off last.
    Continue,
    /// Carries out the last instruction again, from its beginning.
    Repeat,
    /// Answers the confirmation with this id.
    Answer {
        id: String,
        approved: bool,
    },
    /// Shares the screen for this session, and goes on with this instruction or the waiting one.
    ShareScreen(Option<String>),
    StopSharing,
    /// Whether to share the screen from now on without asking inside Skyplane.
    RememberSharing(bool),
    /// Whether to put what the user says into the text field instead of carrying it out.
    ReviewSpeech(bool),
    DismissNotice,
    Open(Page),
    /// Closes the open page.
    Close,
    /// Dismisses the composer immediately if closing is allowed.
    CloseFromKeyboard,
    /// Uses another model. `None` while the user is still connecting one.
    UseProvider(Option<Arc<dyn ModelProvider>>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    /// First-run setup. It stays open until there is a voice.
    Welcome,
    Composer,
    Agent,
    General,
    Access,
    Memory,
    History,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Microphone {
    #[default]
    Off,
    Starting,
    On,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SharingState {
    #[default]
    Off,
    /// The desktop is asking the user.
    Asking,
    On,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Confirmation {
    pub request: PendingConfirmation,
    /// The question to say yes or no to, in the user's language.
    pub question: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Activity {
    pub kind: ActivityKind,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivityKind {
    Instruction,
    Reply,
    Action,
    Problem,
}

/// Everything the interface shows, apart from the microphone's level.
#[derive(Debug, Clone, PartialEq)]
pub struct View {
    /// Counts accepted keyboard dismissals across coalesced view updates.
    pub keyboard_composer_closes: u64,
    pub state: AssistantState,
    pub page: Option<Page>,
    pub microphone: Microphone,
    pub sharing: SharingState,
    pub remembers_sharing: bool,
    /// Whether the user looks over what was heard before it is carried out.
    pub reviews_speech: bool,
    pub confirmation: Option<Confirmation>,
    /// The instruction that waits for the user to share the screen.
    pub request: Option<String>,
    pub notice: Option<String>,
    /// The instruction that was cut off last, which [`Order::Continue`] goes on with. `None` while a turn runs.
    pub unfinished: Option<String>,
    /// Whether the notice is about that.
    pub offers_to_continue: bool,
    /// Whether the notice tells why an instruction failed that can be tried again.
    pub offers_to_retry: bool,
    /// What the user will be told about once it has happened.
    pub watches: Vec<String>,
    pub activity: Vec<Activity>,
}

/// Nothing is going on.
impl Default for View {
    fn default() -> Self {
        Self {
            keyboard_composer_closes: 0,
            state: AssistantState::Idle,
            page: None,
            microphone: Microphone::Off,
            sharing: SharingState::Off,
            remembers_sharing: false,
            reviews_speech: false,
            confirmation: None,
            request: None,
            notice: None,
            unfinished: None,
            offers_to_continue: false,
            offers_to_retry: false,
            watches: Vec::new(),
            activity: Vec::new(),
        }
    }
}

/// Something that happens once.
#[derive(Debug, Clone, PartialEq)]
pub enum Signal {
    /// Puts an instruction that did not work out back into the text field.
    Draft(String),
    /// Adds what was heard to the text field, for the user to correct and send.
    Heard(String),
    /// An instruction that was put back is carried out after all.
    Sent(String),
    /// Something happens at this place on the desktop.
    Point {
        at: Point2D,
        label: String,
    },
    /// The mouse was clicked where the last `Point` was.
    Clicked,
    Drawings {
        drawings: Vec<ScreenAnnotation>,
        display: DisplayDescriptor,
        image_size: (u32, u32),
    },
    /// An answer to show next to what it is about.
    Say(String),
    /// Removes everything from the screen.
    Clear,
    Cue(Cue),
}

/// Short sounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cue {
    ListeningStarted,
    ListeningStopped,
    /// The user has stopped a turn.
    Cancelled,
    Clicked,
    Drawing,
    Done,
    /// Skyplane cannot go on without the user: it asks something, or it failed.
    Attention,
}

/// The assistant's task. Dropping it ends what is going on; [`Assistant::close`] also waits for it.
pub struct Assistant {
    closing: DropGuard,
    orders: mpsc::UnboundedSender<Order>,
    view: watch::Receiver<View>,
    level: watch::Receiver<f32>,
    task: JoinHandle<()>,
}

pub struct Setup {
    pub engine: Arc<TurnEngine>,
    /// Where the routines, the user's words and their history are.
    pub memory: Arc<MemoryStore>,
    pub voice: Arc<dyn Voice>,
    pub sharing: Arc<dyn Sharing>,
    pub remembers_sharing: bool,
    pub reviews_speech: bool,
    pub page: Option<Page>,
}

impl Assistant {
    /// Runs on the current Tokio runtime.
    pub fn start(setup: Setup) -> (Self, mpsc::UnboundedReceiver<Signal>) {
        let (orders, inbox) = mpsc::unbounded_channel();
        let (messages, mail) = mpsc::unbounded_channel();
        let (signals, shown) = mpsc::unbounded_channel();
        let view = watch::Sender::new(View {
            page: setup.page,
            remembers_sharing: setup.remembers_sharing,
            reviews_speech: setup.reviews_speech,
            unfinished: setup.engine.unfinished(),
            ..View::default()
        });
        let level = watch::Sender::new(0.0);
        let (seen, heard) = (view.subscribe(), level.subscribe());
        let settled = CancellationToken::new();
        settled.cancel();
        let state = view.borrow().clone();
        let actor = Actor {
            view: state,
            shown: view,
            engine: setup.engine,
            memory: setup.memory,
            voice: setup.voice,
            desktop: setup.sharing,
            level,
            signals,
            messages,
            hearing: Hearing::default(),
            request: None,
            notice: None,
            turn: None,
            last: None,
            lesson: None,
            shares_to_watch: false,
            settled,
            attempts: 0,
            session: None,
            has_provider: true,
            spanish: false,
            unclear: false,
        };
        let closing = CancellationToken::new();
        let news = actor.engine.subscribe_watches();
        let task = tokio::spawn(actor.run(inbox, mail, news, closing.clone()));
        (Self { closing: closing.drop_guard(), orders, view: seen, level: heard, task }, shown)
    }

    pub fn orders(&self) -> mpsc::UnboundedSender<Order> {
        self.orders.clone()
    }

    pub fn view(&self) -> watch::Receiver<View> {
        self.view.clone()
    }

    /// How loud the user is, from 0 to 1.
    pub fn level(&self) -> watch::Receiver<f32> {
        self.level.clone()
    }

    /// Ends everything and returns once no key is held and nothing is shared any more.
    pub async fn close(self) {
        drop(self.closing);
        let _ = self.task.await;
    }
}

/// An instruction and how it was given.
#[derive(Clone)]
struct Instruction {
    text: String,
    origin: Origin,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Origin {
    /// The user wrote the words themselves.
    Typed,
    /// The user stopped speaking then.
    Spoken { end_ms: f64 },
    /// By a click or a key on something that is there already, such as a pinned one. It may have been heard at first.
    Chosen,
}

impl Origin {
    fn is_spoken(self) -> bool {
        matches!(self, Self::Spoken { .. })
    }

    /// The same words, but now the user has pressed something for them.
    fn chosen_again(self) -> Self {
        if self == Self::Typed { Self::Typed } else { Self::Chosen }
    }
}

/// What is told for a while.
struct Notice {
    text: String,
    /// When it goes away, and with it a request that waits. `None` for as long as the text field is open.
    until: Option<Instant>,
    /// Whether it is about what was cut off, and whether it tells why an instruction failed.
    offers_to_continue: bool,
    offers_to_retry: bool,
}

enum Message {
    /// The numbers tell which attempt, speech or turn the message belongs to.
    Listening(u64, Result<mpsc::UnboundedReceiver<VoiceEvent>, VoiceError>),
    /// Whether there was something to finish when the user asked to send it off.
    Finished(u64, bool),
    Previewed(u64, String),
    /// What was said when the user went silent, before it is certain that they have finished.
    Paused(u64, String),
    Heard(u64, hearing::Heard),
    Shared(u64, Result<(), SharingError>),
    Sharing(u64, SharingEvent),
    Turn(u64, TurnEvent),
    /// A turn was ended from here, and has written down how far it got.
    Interrupted,
    /// What a turn did that was ended from here, while a routine is being taught.
    LeftOff(u64, Vec<Deed>),
    TurnOver(u64, TurnResult),
}

struct Actor {
    engine: Arc<TurnEngine>,
    memory: Arc<MemoryStore>,
    voice: Arc<dyn Voice>,
    desktop: Arc<dyn Sharing>,
    /// The state, and where it is published after every change.
    view: View,
    shown: watch::Sender<View>,
    level: watch::Sender<f32>,
    signals: mpsc::UnboundedSender<Signal>,
    messages: mpsc::UnboundedSender<Message>,
    hearing: Hearing,
    /// What waits for the screen to be shared.
    request: Option<Instruction>,
    notice: Option<Notice>,
    turn: Option<Running>,
    /// The last instruction since Skyplane was started, which [`Order::Repeat`] carries out again.
    last: Option<Instruction>,
    /// The routine that the user is teaching.
    lesson: Option<routines::Lesson>,
    /// The user has turned everything off but the watches, so the screen is shared only for them.
    shares_to_watch: bool,
    /// Cancelled once everything that used the desktop so far has let go of it.
    settled: CancellationToken,
    /// Numbers speeches, turns and attempts to listen or share.
    attempts: u64,
    session: Option<sharing::Session>,
    has_provider: bool,
    /// Whether the user speaks Spanish, and whether their last answer was unclear.
    spanish: bool,
    unclear: bool,
}

impl Actor {
    async fn run(
        mut self,
        mut orders: mpsc::UnboundedReceiver<Order>,
        mut mail: mpsc::UnboundedReceiver<Message>,
        mut news: mpsc::UnboundedReceiver<WatchEvent>,
        closing: CancellationToken,
    ) {
        loop {
            let until = |at: Option<Instant>| async move {
                match at {
                    Some(at) => sleep_until(at).await,
                    None => pending().await,
                }
            };
            let expiry = until(self.notice.as_ref().and_then(|notice| notice.until));
            let silence = until(self.hearing.beginning.as_ref().and_then(|beginning| beginning.until));
            tokio::select! {
                biased;
                () = closing.cancelled() => break,
                Some(order) = orders.recv() => self.obey(order),
                Some(message) = mail.recv() => self.receive(message),
                Some(event) = news.recv() => self.watch_event(event),
                Some(event) = self.hearing.next() => self.hear(event),
                () = expiry => self.expire(),
                () = silence => {
                    self.send_beginning();
                }
            }
            self.start_request();
            self.publish();
        }
        self.stop();
        self.publish();
        self.settled.cancelled().await;
    }

    fn obey(&mut self, order: Order) {
        match order {
            Order::ToggleVoice => {
                if !self.ends_hold() {
                    self.toggle_voice();
                }
            }
            Order::PressTalk { release_follows } => self.press_talk(release_follows),
            Order::ReleaseTalk { held } => self.release_talk(held),
            Order::Stop => self.stop(),
            Order::Submit(text) => self.submit(text.trim()),
            Order::Run(text) => {
                self.write_history(LogKind::Asked, &text);
                self.instruct(Instruction { text, origin: Origin::Chosen });
            }
            Order::Continue => self.go_on(),
            Order::Repeat => self.repeat(),
            Order::Answer { id, approved } => self.answer(&id, approved),
            Order::ShareScreen(text) => {
                if let Some(text) = text {
                    let waited = self.request.take().filter(|request| request.text == text);
                    let origin = match waited {
                        // It was written down when it came.
                        Some(request) => request.origin.chosen_again(),
                        None => {
                            self.write_history(LogKind::Asked, &text);
                            Origin::Typed
                        }
                    };
                    self.request = Some(Instruction { text, origin });
                }
                self.share();
            }
            Order::StopSharing => {
                self.view.remembers_sharing = false;
                self.stop_sharing();
            }
            Order::RememberSharing(on) => {
                self.view.remembers_sharing = on;
                if !on {
                    self.unshare_and_tell("Screen sharing stopped");
                } else if self.view.microphone == Microphone::On || self.request.is_some() {
                    self.share();
                }
            }
            Order::ReviewSpeech(on) => {
                self.view.reviews_speech = on;
                self.hearing.ahead = None;
            }
            Order::DismissNotice => self.dismiss(),
            Order::Open(page) => {
                if self.may_leave_page() {
                    self.view.page = Some(page);
                }
            }
            Order::Close | Order::CloseFromKeyboard => {
                if self.may_leave_page() {
                    if matches!(order, Order::CloseFromKeyboard) && self.view.page == Some(Page::Composer) {
                        self.view.keyboard_composer_closes = self.view.keyboard_composer_closes.wrapping_add(1);
                    }
                    self.view.page = None;
                    self.forget_request();
                }
            }
            Order::UseProvider(provider) => {
                self.has_provider = provider.is_some();
                self.hearing.ahead = None;
                if provider.is_none() {
                    self.lose_watcher();
                }
                if let Some(provider) = provider {
                    // The user agreed to show the screen to the model they had.
                    if !self.view.remembers_sharing {
                        self.unshare_and_tell("Model changed");
                    }
                    if self.stop_turn("Model changed") {
                        self.rest();
                    }
                    self.engine.set_provider(provider);
                    self.observe();
                }
            }
        }
    }

    fn receive(&mut self, message: Message) {
        match message {
            Message::Listening(attempt, result) => self.listening(attempt, result),
            Message::Finished(attempt, was_speaking) => self.finished(attempt, was_speaking),
            Message::Previewed(speech, text) => self.previewed(speech, text),
            Message::Paused(speech, text) => self.paused(speech, &text),
            Message::Heard(speech, heard) => self.heard(speech, heard),
            Message::Shared(attempt, result) => self.shared(attempt, result),
            Message::Sharing(attempt, event) => self.sharing_event(attempt, event),
            Message::Turn(turn, event) => self.turn_event(turn, event),
            Message::Interrupted => self.look_for_unfinished(),
            Message::LeftOff(turn, deeds) => self.learn_done(turn, &deeds),
            Message::TurnOver(turn, result) => self.turn_over(turn, result),
        }
    }

    /// Setup cannot be left without a voice.
    fn may_leave_page(&self) -> bool {
        self.view.page != Some(Page::Welcome) || self.voice.is_ready()
    }

    fn publish(&mut self) {
        self.view.request = self.request.as_ref().map(|request| request.text.clone());
        self.view.notice = self.notice.as_ref().map(|notice| notice.text.clone());
        self.view.offers_to_continue = self.notice.as_ref().is_some_and(|notice| notice.offers_to_continue);
        self.view.offers_to_retry = self.notice.as_ref().is_some_and(|notice| notice.offers_to_retry);
        self.shown.send_if_modified(|shown| {
            let changed = *shown != self.view;
            if changed {
                shown.clone_from(&self.view);
            }
            changed
        });
    }

    fn signal(&self, signal: Signal) {
        // Without an interface there is nobody to tell.
        let _ = self.signals.send(signal);
    }

    /// For work that uses the desktop: what to wait for before it, and what to drop after it.
    fn take_turns(&mut self) -> (CancellationToken, DropGuard) {
        let done = CancellationToken::new();
        (std::mem::replace(&mut self.settled, done.clone()), done.drop_guard())
    }

    fn next_attempt(&mut self) -> u64 {
        self.attempts += 1;
        self.attempts
    }

    fn set_state(&mut self, state: AssistantState) {
        use AssistantState as State;
        let is_busy = |state: &State| matches!(state, State::Thinking { .. } | State::Acting { .. } | State::Verifying);
        if is_busy(&state) != is_busy(&self.view.state) {
            self.voice.set_assistant_busy(is_busy(&state));
        }
        self.view.state = state;
    }

    /// Nothing is going on, except perhaps listening.
    fn rest(&mut self) {
        self.set_state(match self.view.microphone {
            Microphone::On => AssistantState::Listening { partial_transcript: String::new() },
            Microphone::Off | Microphone::Starting => AssistantState::Idle,
        });
    }

    fn stop(&mut self) {
        self.end(false);
    }

    /// Ends the turn and listening, and sharing as well unless something still needs it.
    fn end(&mut self, keeps_sharing: bool) {
        if self.turn.is_some() {
            self.signal(Signal::Cue(Cue::Cancelled));
        }
        if !keeps_sharing {
            self.unshare("Stopped");
        }
        self.stop_turn("Stopped");
        // An answer stays after its turn.
        self.signal(Signal::Clear);
        self.stop_listening();
        self.dismiss();
        self.set_state(AssistantState::Idle);
    }

    fn fail(&mut self, message: &str) {
        self.rest();
        self.report(message);
    }

    fn report(&mut self, message: &str) {
        self.log(ActivityKind::Problem, message);
        self.notify(message);
    }

    // What is shown for a while

    fn notify(&mut self, text: &str) {
        self.notify_for(NOTICE, text);
    }

    fn notify_for(&mut self, time: Duration, text: &str) {
        self.notice = Some(Notice {
            text: text.chars().take(MAX_NOTICE_LENGTH).collect(),
            until: Some(Instant::now() + time),
            offers_to_continue: false,
            offers_to_retry: false,
        });
    }

    /// The notice goes, and so does the instruction that waits for the screen.
    fn dismiss(&mut self) {
        self.notice = None;
        self.request = None;
    }

    fn expire(&mut self) {
        // The open text field shows what it needs for as long as the user likes.
        match &mut self.notice {
            Some(notice) if self.request.is_some() && self.view.page == Some(Page::Composer) => notice.until = None,
            _ => self.dismiss(),
        }
    }

    fn log(&mut self, kind: ActivityKind, text: &str) {
        let activity = &mut self.view.activity;
        activity.push(Activity { kind, text: text.to_owned() });
        let surplus = activity.len().saturating_sub(MAX_ACTIVITY);
        activity.drain(..surplus);
    }

    /// Writes down what the user said or typed, for them to read later.
    fn write_history(&self, kind: LogKind, text: &str) {
        // Without its memory the assistant still works.
        let _ = self.memory.log(kind, text, "", None);
    }

    fn set_confirmation(&mut self, request: Option<PendingConfirmation>) {
        self.unclear = false;
        let question = prompt_hint(self.spanish, false);
        self.view.confirmation = request.map(|request| Confirmation { request, question });
    }

    /// While nobody listens, a question is answered by key or by click. Only a page gets the keys on every
    /// desktop.
    fn open_question(&mut self) {
        if self.view.confirmation.is_some() && self.view.microphone == Microphone::Off {
            self.view.page = Some(Page::Composer);
        }
    }

    /// Asks again, in the language of the unclear answer.
    fn ask_again(&mut self) {
        self.unclear = true;
        let question = prompt_hint(self.spanish, true);
        if let Some(confirmation) = &mut self.view.confirmation {
            confirmation.question = question;
        }
    }
}
