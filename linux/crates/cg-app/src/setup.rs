//! What stands behind the settings: the model providers, the voice models and the memory.
//!
//! One task owns the [`SetupView`] and carries out the [`SetupOrder`]s. Slower work comes back as
//! messages; those that belong to something the user has replaced or cancelled since are dropped.

pub mod agents;
mod connecting;
mod hearing;
mod notes;
mod paused;
pub mod shortcuts;
#[cfg(test)]
mod tests;
mod updates;
pub mod voices;

use crate::settings::{Settings, SettingsFile};
use crate::updates::{Updates, Way};
use agents::Agents;
use cg_core::assistant::{Cue, Order, Page, View};
use cg_core::memory::MemoryStore;
use cg_desktop::apps::Application;
use cg_desktop::hotkeys::Wanted;
use cg_desktop::paused::PausedApp;
use cg_ui::setup::{MOST_PINNED, SetupOrder, SetupView, Shortcut};
use connecting::Connecting;
use hearing::Hearing;
use semver::Version;
use shortcuts::Shortcuts;
use std::sync::Arc;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use updates::News;
use voices::Voices;

/// What the setup works with.
pub struct Parts {
    pub settings: Arc<SettingsFile>,
    pub agents: Arc<dyn Agents>,
    pub voices: Arc<dyn Voices>,
    pub memory: Arc<MemoryStore>,
    pub updates: Arc<dyn Updates>,
    /// The shortcuts to ask the system for, where Skyplane chooses the keys.
    pub wanted: watch::Sender<Wanted>,
    /// Reads which applications there are, which can take a moment.
    pub installed: Arc<dyn Fn() -> Vec<Application> + Send + Sync>,
    /// The applications that Skyplane keeps out of.
    pub paused: watch::Sender<Vec<PausedApp>>,
    /// The task the assistant is at, whose notes are shown.
    pub current_task: Box<dyn Fn() -> Option<i64> + Send + Sync>,
    pub assistant: watch::Receiver<View>,
    pub assistant_orders: mpsc::UnboundedSender<Order>,
    pub return_focus: Box<dyn Fn() + Send + Sync>,
    /// Plays a sound and returns at once.
    pub play: Box<dyn Fn(Cue) + Send + Sync>,
    /// Shows a notification and returns at once.
    pub notify: Box<dyn Fn(String) + Send + Sync>,
}

/// Why the setup ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    Quit,
    /// Another version was installed, and has to start.
    Replaced,
}

enum Message {
    Agents(connecting::News),
    Voices(hearing::News),
    Shortcuts(Vec<Shortcut>),
    Installed(Vec<Application>),
    Update(u64, News),
}

/// Something that goes on until it is replaced.
#[derive(Default)]
struct Job {
    number: u64,
    task: Option<JoinHandle<()>>,
}

impl Job {
    /// Ends what goes on, and does `work` instead. Its messages have to carry the number that it gets.
    fn start<F: Future<Output = ()> + Send + 'static>(&mut self, work: impl FnOnce(u64) -> F) {
        self.stop();
        self.task = Some(tokio::spawn(work(self.number)));
    }

    /// Whether what has this number still counts.
    fn is_current(&self, number: u64) -> bool {
        self.number == number
    }

    /// The same as [`Self::stop`], but what comes next still finds the task, and waits for its end.
    fn give_up(&mut self) {
        self.number += 1;
        if let Some(task) = &self.task {
            task.abort();
        }
    }

    fn stop(&mut self) -> Option<JoinHandle<()>> {
        self.number += 1;
        self.task.take().inspect(JoinHandle::abort)
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.stop();
    }
}

pub struct Setup {
    parts: Parts,
    view: SetupView,
    shown: watch::Sender<SetupView>,
    messages: mpsc::UnboundedSender<Message>,
    mail: mpsc::UnboundedReceiver<Message>,
    page: Option<Page>,
    connecting: Connecting,
    hearing: Hearing,
    shortcuts: Shortcuts,
    /// The applications that were there when the page for them was opened.
    installed: Vec<Application>,
    /// Looks for new versions.
    updates: Job,
    /// The version that waits to be installed.
    downloaded: Option<Version>,
    is_replaced: bool,
}

/// Tells the setup what the desktop has granted.
pub struct ShortcutsSender(mpsc::UnboundedSender<Message>);

impl ShortcutsSender {
    pub fn send(&self, shortcuts: Vec<Shortcut>) {
        // Nobody reads it once the program ends.
        let _ = self.0.send(Message::Shortcuts(shortcuts));
    }
}

impl Setup {
    /// Starts with what the settings say and checks the providers. The interface ends when this is dropped.
    pub fn new(parts: Parts) -> (Self, watch::Receiver<SetupView>) {
        let (messages, mail) = mpsc::unbounded_channel();
        let settings = parts.settings.get();
        let view = SetupView { installs_updates: parts.updates.way() == Way::ByItself, ..SetupView::default() };
        let (shown, seen) = watch::channel(view.clone());
        let shortcuts = Shortcuts::new(parts.wanted.clone());
        let mut setup = Self {
            parts,
            view,
            shown,
            messages,
            mail,
            page: None,
            connecting: Connecting::default(),
            hearing: Hearing::default(),
            shortcuts,
            installed: Vec::new(),
            updates: Job::default(),
            downloaded: None,
            is_replaced: false,
        };
        setup.show_choices();
        setup.order(Order::UseProvider(None));
        if let Some(choice) = settings.agent {
            setup.use_agent(choice);
        }
        setup.list_agents();
        setup.check_voice();
        setup.list_voices();
        setup.list_notes();
        setup.list_apps();
        setup.check();
        setup.follow_updates();
        setup.publish();
        (setup, seen)
    }

    pub fn shortcuts(&self) -> ShortcutsSender {
        ShortcutsSender(self.messages.clone())
    }

    /// Carries out orders until the user quits or another version is in place.
    pub async fn run(&mut self, orders: &mut mpsc::UnboundedReceiver<SetupOrder>) -> End {
        while !self.is_replaced {
            tokio::select! {
                order = orders.recv() => match order {
                    Some(SetupOrder::Quit) | None => return End::Quit,
                    Some(order) => self.obey(order),
                },
                Some(message) = self.mail.recv() => self.receive(message),
                Ok(()) = self.parts.assistant.changed() => {
                    let before = self.page;
                    let (remembers_sharing, reviews_speech);
                    {
                        let view = self.parts.assistant.borrow_and_update();
                        (self.page, remembers_sharing) = (view.page, view.remembers_sharing);
                        reviews_speech = view.reviews_speech;
                    }
                    let page = self.page;
                    let kept = self.parts.settings.get();
                    if (remembers_sharing, reviews_speech) != (kept.remembers_sharing, kept.reviews_speech) {
                        self.parts.settings.change(|settings| {
                            (settings.remembers_sharing, settings.reviews_speech) = (remembers_sharing, reviews_speech);
                        });
                    }
                    if before != page && (page == Some(Page::Memory) || before == Some(Page::Memory)) {
                        self.view.note_problem = None;
                        // What the user deleted is gone for good once they leave the page.
                        self.view.forgotten.clear();
                        // The assistant takes notes too.
                        self.list_notes();
                    }
                    if before == Some(Page::History) || page == Some(Page::History) {
                        // It grows while the page is open.
                        self.list_history();
                    }
                    if before != page {
                        // The user may have installed Superwhisper since.
                        self.list_voices();
                        self.watch_superwhisper();
                    }
                    if before != page && page == Some(Page::Access) {
                        self.find_apps();
                    }
                }
            }
            self.publish();
        }
        End::Replaced
    }

    /// Ends the provider's process.
    pub async fn close(&mut self) {
        self.connecting.choice.stop();
        if let Some(provider) = self.connecting.provider.take() {
            provider.shutdown().await;
        }
    }

    fn obey(&mut self, order: SetupOrder) {
        match order {
            SetupOrder::MoveBar(position) => {
                self.choose(|settings| settings.position = position);
            }
            SetupOrder::UseScreen(screen) => {
                self.choose(|settings| settings.screen = screen);
            }
            SetupOrder::UseMinimal(minimal) => {
                self.choose(|settings| settings.minimal = minimal);
            }
            SetupOrder::Pin(text) => {
                if self.view.pinned.len() < MOST_PINNED && !self.view.pinned.contains(&text) {
                    self.choose(|settings| settings.pinned.push(text));
                }
            }
            SetupOrder::Unpin(text) => {
                self.choose(|settings| settings.pinned.retain(|pinned| *pinned != text));
            }
            SetupOrder::PauseApp(id) => self.pause_app(&id),
            SetupOrder::ResumeApp(id) => self.resume_app(&id),
            SetupOrder::RecordShortcut => self.record_shortcut(),
            SetupOrder::KeepShortcuts => self.keep_shortcuts(),
            SetupOrder::UseShortcut { key, keys } => self.use_shortcut(key, keys),
            SetupOrder::UseAutomaticUpdates(is_on) => self.turn_updates(is_on),
            SetupOrder::CheckForUpdates => self.look_for_updates(),
            SetupOrder::InstallUpdate => self.install_update(),
            SetupOrder::Finish => {
                self.parts.settings.change(|settings| settings.is_set_up = true);
                (self.parts.play)(Cue::Done);
            }
            SetupOrder::ReturnFocus => (self.parts.return_focus)(),
            // It ends `run`.
            SetupOrder::Quit => {}
            SetupOrder::Refresh
            | SetupOrder::UseAgent { .. }
            | SetupOrder::UseCustomAgent(_)
            | SetupOrder::SignIn(_)
            | SetupOrder::CancelConnecting
            | SetupOrder::SaveKey { .. }
            | SetupOrder::RemoveKey(_) => self.obey_agents(order),
            SetupOrder::UseVoice(_)
            | SetupOrder::UseVoiceModel(_)
            | SetupOrder::ConnectVoice { .. }
            | SetupOrder::DisconnectVoice
            | SetupOrder::Download
            | SetupOrder::CancelDownload => self.obey_voices(order),
            SetupOrder::Remember { .. }
            | SetupOrder::Forget(_)
            | SetupOrder::ForgetAll(_)
            | SetupOrder::RestoreNotes
            | SetupOrder::ClearHistory => self.obey_notes(order),
        }
    }

    fn receive(&mut self, message: Message) {
        match message {
            Message::Agents(news) => self.agents_news(news),
            Message::Voices(news) => self.voices_news(news),
            Message::Shortcuts(shortcuts) => self.shortcuts_answered(shortcuts),
            Message::Installed(apps) => {
                self.installed = apps;
                self.list_apps();
            }
            Message::Update(number, news) if self.updates.is_current(number) => self.updated(news),
            // Replaced or cancelled.
            Message::Update(..) => {}
        }
    }

    fn publish(&self) {
        self.shown.send_if_modified(|shown| {
            let changed = *shown != self.view;
            if changed {
                shown.clone_from(&self.view);
            }
            changed
        });
    }

    /// Keeps a choice of the user, and shows it.
    fn choose(&mut self, change: impl FnOnce(&mut Settings)) {
        self.parts.settings.change(change);
        self.show_choices();
    }

    /// What the settings show just as it is kept.
    fn show_choices(&mut self) {
        let Settings { position, screen, minimal, pinned, automatic_updates, .. } = self.parts.settings.get();
        self.view = SetupView { position, screen, minimal, pinned, automatic_updates, ..std::mem::take(&mut self.view) };
    }

    /// A step that can be the last one of the first-run setup is done.
    fn first_run_goes_on(&self) {
        if !self.parts.settings.get().is_set_up {
            (self.parts.play)(Cue::Done);
        }
    }

    fn order(&self, order: Order) {
        // The assistant is gone only while the program ends.
        let _ = self.parts.assistant_orders.send(order);
    }
}
