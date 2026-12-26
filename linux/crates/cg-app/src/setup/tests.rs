use super::agents::{Agents, Checked};
use super::voices::{Choice as Voice, Progress, Voices};
use super::{End, Parts, Setup, ShortcutsSender, shortcuts};
use crate::settings::{Agent as Choice, SettingsFile};
use crate::updates::{self, Release, Updates, Way};
use async_trait::async_trait;
use cg_core::assistant::{Cue, Order, Page, View};
use cg_core::capabilities::{AuthMode, ProviderCapabilities, ProviderHealth};
use cg_core::memory::{LogKind, MemoryScope, MemoryStore, TaskState};
use cg_core::models::{AssistantState, ModelDecision, TurnContext};
use cg_core::ports::{ChunkHandler, ModelProvider, ProviderError};
use cg_desktop::apps::Application;
use cg_desktop::hotkeys::{Hotkey, Wanted};
use cg_desktop::paused::PausedApp;
use cg_speech::models::{CATALOG, VoiceModel};
use cg_speech::services::Service;
use cg_speech::superwhisper::Mode;
use cg_ui::placement::Position;
use cg_ui::setup::{
    AgentStatus, App, Download, KeyChoice, MOST_PINNED, NoteKind, SetupOrder, SetupView, Shortcut, Update, VoiceKind,
    VoiceService,
};
use semver::Version;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tempfile::TempDir;
use tokio::sync::{Notify, mpsc, watch};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

/// What happens to the providers, in order.
type Log = Arc<Mutex<Vec<String>>>;

struct FakeProvider {
    health: ProviderHealth,
    log: Log,
}

#[async_trait]
impl ModelProvider for FakeProvider {
    fn capabilities(&self) -> ProviderCapabilities {
        self.health.capabilities.clone()
    }
    async fn health_check(&self) -> ProviderHealth {
        self.health.clone()
    }
    async fn decide(&self, _: &TurnContext, _: ChunkHandler<'_>, _: &CancellationToken) -> Result<ModelDecision, ProviderError> {
        Err(ProviderError::Cancelled)
    }
    async fn warm_up(&self) {
        self.log.lock().unwrap().push(format!("start {}", self.health.capabilities.default_model));
    }
    async fn shutdown(&self) {
        self.log.lock().unwrap().push(format!("end {}", self.health.capabilities.default_model));
    }
}

#[derive(Default)]
struct FakeAgents {
    ready: Mutex<HashMap<String, AgentStatus>>,
    custom: Mutex<bool>,
    log: Log,
    /// A sign-in waits for the user.
    signed_in: Notify,
}

const KEY: &str = "openrouter-api";

impl FakeAgents {
    fn set(&self, id: &str, status: AgentStatus) {
        self.ready.lock().unwrap().insert(id.into(), status);
    }

    fn health(&self, id: &str, model: &str) -> Checked {
        let status = *self.ready.lock().unwrap().get(id).unwrap_or(&AgentStatus::SignedOut);
        let capabilities = ProviderCapabilities {
            provider_id: id.into(),
            display_name: id.into(),
            auth_mode: if id == KEY { AuthMode::ApiKey } else { AuthMode::SubscriptionCli },
            supports_images: true,
            supports_cancellation: true,
            default_model: model.into(),
            available_models: vec![format!("{id}-model"), "other".into()],
            takes_small_steps: false,
            notes: String::new(),
        };
        let state = match status {
            AgentStatus::Ready | AgentStatus::FromEnvironment => Ok(String::new()),
            AgentStatus::Unclear => Err(ProviderError::Other("The command took too long".into())),
            _ => Err(ProviderError::UserFacing("Sign in first.".into())),
        };
        Checked { health: ProviderHealth::new(capabilities, state), status }
    }

    fn ids(&self) -> Vec<&'static str> {
        let mut ids = vec!["codex-subscription", "claude-subscription", KEY];
        ids.extend(self.custom.lock().unwrap().then_some("acp-custom"));
        ids
    }
}

#[async_trait]
impl Agents for FakeAgents {
    fn list(&self) -> Vec<ProviderCapabilities> {
        self.ids().into_iter().map(|id| self.health(id, &format!("{id}-model")).health.capabilities).collect()
    }
    async fn check(self: Arc<Self>) -> Vec<Checked> {
        self.ids().into_iter().map(|id| self.health(id, &format!("{id}-model"))).collect()
    }
    async fn provider(&self, id: &str, model: &str) -> Option<Arc<dyn ModelProvider>> {
        let known = self.ids().contains(&id);
        known.then(|| Arc::new(FakeProvider { health: self.health(id, model).health, log: self.log.clone() }) as _)
    }
    async fn sign_in(&self, id: &str) -> Result<(), String> {
        self.signed_in.notified().await;
        self.set(id, AgentStatus::Ready);
        Ok(())
    }
    async fn add(&self, command: &str) -> Result<(), String> {
        if command != "my-agent --acp" {
            return Err("The command is not installed.".into());
        }
        *self.custom.lock().unwrap() = true;
        self.set("acp-custom", AgentStatus::Ready);
        Ok(())
    }
    async fn save_key(&self, id: &str, key: &str) -> Result<(), String> {
        if key != "good" {
            return Err("Check your API key.".into());
        }
        self.set(id, AgentStatus::Ready);
        Ok(())
    }
    async fn remove_key(&self, id: &str) -> Result<(), String> {
        self.set(id, AgentStatus::SignedOut);
        Ok(())
    }
}

#[derive(Default)]
struct FakeVoices {
    installed: Mutex<Vec<&'static str>>,
    selected: Mutex<Option<Voice>>,
    /// By the names they are stored under.
    keys: Mutex<HashMap<String, String>>,
    has_superwhisper: Mutex<bool>,
    superwhisper_mode: Mutex<Option<Mode>>,
    /// A key called "slow" waits for this.
    answers: Notify,
    /// Lets the last half of a download arrive.
    arrives: Notify,
    downloads: Mutex<usize>,
}

/// Counts the downloads that go on at the same time.
struct Running<'a>(&'a Mutex<usize>);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        *self.0.lock().unwrap() -= 1;
    }
}

#[async_trait]
impl Voices for FakeVoices {
    fn is_installed(&self, model: &VoiceModel) -> bool {
        self.installed.lock().unwrap().contains(&model.id)
    }
    fn has_superwhisper(&self) -> bool {
        *self.has_superwhisper.lock().unwrap()
    }
    async fn superwhisper_mode(&self) -> Option<Mode> {
        *self.superwhisper_mode.lock().unwrap()
    }
    fn select(&self, choice: &Voice) {
        *self.selected.lock().unwrap() = Some(choice.clone());
    }
    async fn check(&self) -> Result<bool, String> {
        // Nothing is selected before the user changes what the settings say.
        let selected = self.selected.lock().unwrap().clone();
        let Some(Voice::Service { service, .. }) = selected else { return Ok(false) };
        Ok(!service.needs_key || self.keys.lock().unwrap().contains_key(&service.key_name()))
    }
    async fn connect(&self, service: &Service, key: &str) -> Result<(), String> {
        if key == "slow" {
            self.answers.notified().await;
        }
        if key == "bad" {
            return Err("Check your key.".into());
        }
        self.keys.lock().unwrap().insert(service.key_name(), key.into());
        Ok(())
    }
    async fn disconnect(&self, service: &Service) -> Result<(), String> {
        self.keys.lock().unwrap().remove(&service.key_name());
        Ok(())
    }
    async fn download(&self, model: &'static VoiceModel, progress: Progress) -> Result<(), String> {
        let running = Running(&self.downloads);
        {
            let mut downloads = running.0.lock().unwrap();
            *downloads += 1;
            assert_eq!(*downloads, 1, "two downloads write to one file");
        }
        progress(0.5);
        self.arrives.notified().await;
        self.installed.lock().unwrap().push(model.id);
        Ok(())
    }
}

struct FakeUpdates {
    way: Way,
    /// What is out, or why that cannot be found out.
    found: Mutex<Result<Option<Release>, String>>,
    /// Whether the user lets it be installed.
    installs: Mutex<bool>,
    looked: Notify,
    /// Whether downloads arrive.
    arrives: Mutex<bool>,
}

#[async_trait]
impl Updates for FakeUpdates {
    fn way(&self) -> Way {
        self.way
    }
    async fn find(&self) -> Result<Option<Release>, String> {
        self.looked.notify_one();
        self.found.lock().unwrap().clone()
    }
    async fn download(&self, _: &Release, progress: updates::Progress) -> Result<(), String> {
        progress(0.5);
        if *self.arrives.lock().unwrap() { Ok(()) } else { Err("The connection is gone".into()) }
    }
    async fn install(&self, _: &Version) -> Result<(), String> {
        if *self.installs.lock().unwrap() { Ok(()) } else { Err("Request dismissed".into()) }
    }
}

struct User {
    updates: Arc<FakeUpdates>,
    notifications: Arc<Mutex<Vec<String>>>,
    agents: Arc<FakeAgents>,
    voices: Arc<FakeVoices>,
    memory: Arc<MemoryStore>,
    settings: Arc<SettingsFile>,
    assistant: watch::Sender<View>,
    orders: mpsc::UnboundedSender<SetupOrder>,
    given: mpsc::UnboundedReceiver<Order>,
    played: Arc<Mutex<Vec<Cue>>>,
    wanted: watch::Receiver<Wanted>,
    paused: watch::Receiver<Vec<PausedApp>>,
    shortcuts: ShortcutsSender,
    view: watch::Receiver<SetupView>,
    task: JoinHandle<End>,
    _folder: TempDir,
}

/// Starts the setup of a user who has this agent, or is new.
fn user(agent: Option<&str>, prepare: impl FnOnce(&FakeAgents)) -> User {
    user_with(agent, prepare, Way::ByItself, Ok(None))
}

/// Starts the setup of a user for whom these updates are out.
fn updating(way: Way, found: Result<Option<Release>, String>) -> User {
    user_with(None, |_| {}, way, found)
}

fn user_with(agent: Option<&str>, prepare: impl FnOnce(&FakeAgents), way: Way, found: Result<Option<Release>, String>) -> User {
    let updates = Arc::new(FakeUpdates {
        way,
        found: Mutex::new(found),
        installs: Mutex::new(true),
        looked: Notify::new(),
        arrives: Mutex::new(true),
    });
    let notifications = Arc::new(Mutex::new(Vec::new()));
    let notified = notifications.clone();
    let folder = tempfile::tempdir().unwrap();
    let settings = Arc::new(SettingsFile::open(folder.path().join("settings.json")));
    if let Some(id) = agent {
        settings.change(|settings| {
            settings.agent = Some(Choice { id: id.into(), model: "other".into() });
            settings.is_set_up = true;
        });
    }
    let (agents, voices) = (Arc::new(FakeAgents::default()), Arc::new(FakeVoices::default()));
    prepare(&agents);
    let memory = Arc::new(MemoryStore::in_memory().unwrap());
    let assistant = watch::Sender::new(View { remembers_sharing: true, ..View::default() });
    let (assistant_orders, given) = mpsc::unbounded_channel();
    let played = Arc::new(Mutex::new(Vec::new()));
    let heard = played.clone();
    let (wanted, wants) = watch::channel(shortcuts::chosen(&settings.get()));
    let (paused, pauses) = watch::channel(Vec::new());
    let (mut setup, view) = Setup::new(Parts {
        settings: settings.clone(),
        agents: agents.clone(),
        voices: voices.clone(),
        memory: memory.clone(),
        updates: updates.clone(),
        wanted,
        installed: Arc::new(|| [("slack", "Slack"), ("firefox", "Firefox")].map(|(id, name)| installed(id, name)).into()),
        paused,
        current_task: Box::new(|| None),
        assistant: assistant.subscribe(),
        assistant_orders,
        return_focus: Box::new(|| {}),
        play: Box::new(move |cue| heard.lock().unwrap().push(cue)),
        notify: Box::new(move |message| notified.lock().unwrap().push(message)),
    });
    let shortcuts = setup.shortcuts();
    let (orders, mut inbox) = mpsc::unbounded_channel();
    let task = tokio::spawn(async move {
        let end = setup.run(&mut inbox).await;
        setup.close().await;
        end
    });
    User {
        updates,
        notifications,
        agents,
        voices,
        memory,
        settings,
        assistant,
        orders,
        given,
        played,
        wanted: wants,
        paused: pauses,
        shortcuts,
        view,
        task,
        _folder: folder,
    }
}

impl User {
    fn order(&self, order: SetupOrder) {
        assert!(self.orders.send(order).is_ok(), "the setup is gone");
    }

    async fn until(&mut self, condition: impl Fn(&SetupView) -> bool) -> SetupView {
        let seen = tokio::time::timeout(Duration::from_secs(5), self.view.wait_for(condition));
        seen.await.expect("it never happened").expect("the setup ended").clone()
    }

    async fn checked(&mut self) -> SetupView {
        self.until(|view| view.detected.is_some()).await
    }

    /// The model the assistant is told to use next. `None` for no model.
    async fn next_model(&mut self) -> Option<String> {
        loop {
            let order = tokio::time::timeout(Duration::from_secs(5), self.given.recv());
            if let Order::UseProvider(provider) = order.await.expect("no order came").expect("the setup ended") {
                return provider.map(|provider| provider.capabilities().default_model);
            }
        }
    }

    /// Who gets the speech, and which model there.
    fn hearer(&self) -> (&'static str, String) {
        match self.voices.selected.lock().unwrap().as_ref().expect("a voice") {
            Voice::Service { service, model } => (service.id, model.clone()),
            choice => (choice.id(), String::new()),
        }
    }

    fn connect_voice(&self, address: &str, model: &str, key: &str) {
        self.order(SetupOrder::ConnectVoice { address: address.into(), model: model.into(), key: key.into() });
    }

    /// The keys that the system is asked for next.
    async fn wanted(&mut self) -> Vec<String> {
        let changed = tokio::time::timeout(Duration::from_secs(5), self.wanted.changed());
        changed.await.expect("nothing was asked for").expect("the setup ended");
        self.wanted.borrow_and_update().iter().map(|(_, keys)| keys.clone()).collect()
    }

    /// The system gives all the keys it was asked for, but not `taken`.
    fn grant_all_but(&self, taken: &str) {
        let answer = |(key, keys): &(Hotkey, String)| Shortcut {
            key: *key,
            name: key.id(),
            keys: keys.to_uppercase(),
            choice: Some(KeyChoice { keys: keys.clone(), is_granted: keys != taken }),
        };
        self.shortcuts.send(self.wanted.borrow().iter().map(answer).collect());
    }

    /// Presses these keys for a shortcut, or goes back to its default ones.
    fn use_keys(&self, key: Hotkey, keys: Option<&str>) {
        self.order(SetupOrder::UseShortcut { key, keys: keys.map(Into::into) });
    }

    fn active(&self) -> Option<String> {
        self.view.borrow().active().map(|agent| agent.id.clone())
    }
}

#[tokio::test]
async fn a_new_user_makes_the_first_choice() {
    let mut user = user(None, |agents| agents.set("claude-subscription", AgentStatus::Ready));
    let view = user.checked().await;
    let detected: Vec<_> = view.detected.unwrap().into_iter().map(|agent| agent.title).collect();
    assert_eq!((detected, user.active()), (vec!["Claude".to_owned()], None));
    assert_eq!(user.next_model().await, None);
    user.order(SetupOrder::UseAgent { id: "claude-subscription".into(), model: "other".into() });
    assert_eq!(user.next_model().await.as_deref(), Some("other"));
    let view = user.until(|view| view.active().is_some()).await;
    assert_eq!((view.model(), view.message.as_deref()), ("other", Some("Now using other")));
    assert_eq!(user.settings.get().agent.unwrap().id, "claude-subscription");
}

#[tokio::test]
async fn the_last_choice_is_used_at_the_next_start() {
    let mut user = user(Some("claude-subscription"), |agents| {
        agents.set("codex-subscription", AgentStatus::Ready);
        agents.set("claude-subscription", AgentStatus::Ready);
    });
    assert_eq!((user.next_model().await, user.next_model().await), (None, Some("other".into())));
    let view = user.checked().await;
    assert_eq!((user.active().as_deref(), view.message), (Some("claude-subscription"), None));
}

#[tokio::test]
async fn a_signed_out_subscription_is_replaced_but_never_a_service() {
    let codex = |agents: &FakeAgents| agents.set("codex-subscription", AgentStatus::Ready);
    let mut signed_out = user(Some("claude-subscription"), codex);
    signed_out.until(|view| view.active().is_some_and(|agent| agent.id == "codex-subscription")).await;

    let mut service = user(Some(KEY), codex);
    let view = service.until(|view| view.detected.is_some() && view.message.is_some()).await;
    assert_eq!(service.active().as_deref(), Some(KEY));
    assert_eq!(view.message.unwrap(), "openrouter-api disconnected. Choose another agent or reconnect.");
}

#[tokio::test]
async fn signing_in_can_be_cancelled_and_ends_with_the_agent_in_use() {
    let mut user = user(None, |_| {});
    user.checked().await;
    user.order(SetupOrder::SignIn("codex-subscription".into()));
    user.until(|view| view.connecting.as_deref() == Some("codex-subscription")).await;
    user.order(SetupOrder::CancelConnecting);
    user.until(|view| view.connecting.is_none() && view.message.is_none()).await;
    user.order(SetupOrder::SignIn("claude-subscription".into()));
    user.until(|view| view.connecting.is_some()).await;
    user.agents.signed_in.notify_waiters();
    user.agents.signed_in.notify_one();
    let view = user.until(|view| view.connecting.is_none()).await;
    assert_eq!((user.active().as_deref(), view.message.as_deref()), (Some("claude-subscription"), Some("Connected Claude.")));
    user.until(|view| view.active().is_some_and(|agent| agent.status == AgentStatus::Ready)).await;
}

#[tokio::test]
async fn a_key_is_used_once_it_works_and_not_after_it_is_removed() {
    let mut user = user(None, |_| {});
    user.checked().await;
    user.order(SetupOrder::SaveKey { id: KEY.into(), key: "bad".into() });
    let view = user.until(|view| view.connecting.is_none() && view.message.is_some()).await;
    assert_eq!((user.active(), view.message.as_deref()), (None, Some("Check your API key.")));
    user.order(SetupOrder::SaveKey { id: KEY.into(), key: "good".into() });
    user.until(|view| view.active().is_some_and(|agent| agent.id == KEY && agent.status == AgentStatus::Ready)).await;
    user.order(SetupOrder::RemoveKey(KEY.into()));
    let view = user.until(|view| view.message.as_ref().is_some_and(|message| message.contains("disconnected"))).await;
    assert_eq!(view.active().unwrap().id, KEY);
    user.until(|view| view.active().unwrap().status == AgentStatus::SignedOut).await;
}

#[tokio::test]
async fn an_agent_that_does_not_answer_the_check_is_kept() {
    let mut user = user(Some("claude-subscription"), |agents| {
        agents.set("claude-subscription", AgentStatus::Unclear);
        agents.set("codex-subscription", AgentStatus::Ready);
    });
    let view = user.checked().await;
    assert_eq!(view.active().unwrap().status, AgentStatus::Unclear);
    assert_eq!(view.message.as_deref(), Some("Claude could not be checked: The command took too long"));
    assert_eq!(user.active().as_deref(), Some("claude-subscription"));
    user.agents.set("claude-subscription", AgentStatus::Ready);
    user.order(SetupOrder::Refresh);
    let view = user.until(|view| view.active().unwrap().status == AgentStatus::Ready).await;
    assert_eq!(view.message, None);
}

#[tokio::test]
async fn the_screen_of_the_bar_is_remembered() {
    let mut user = user(None, |_| {});
    user.order(SetupOrder::UseScreen(Some("DP-2".into())));
    user.until(|view| view.screen.as_deref() == Some("DP-2")).await;
    assert_eq!(user.settings.get().screen.as_deref(), Some("DP-2"));
    user.order(SetupOrder::UseScreen(None));
    user.until(|view| view.screen.is_none()).await;
    assert_eq!(user.settings.get().screen, None);
}

#[tokio::test]
async fn pinned_instructions_are_remembered_once_and_up_to_a_limit() {
    let mut user = user(None, |_| {});
    let texts: Vec<_> = (0..=MOST_PINNED).map(|number| format!("Open report {number}")).collect();
    user.order(SetupOrder::Pin(texts[0].clone()));
    texts.iter().for_each(|text| user.order(SetupOrder::Pin(text.clone())));
    user.until(|view| view.pinned == texts[..MOST_PINNED]).await;
    user.order(SetupOrder::Unpin(texts[0].clone()));
    user.until(|view| view.pinned == texts[1..MOST_PINNED]).await;
    assert_eq!(user.settings.get().pinned, texts[1..MOST_PINNED]);
}

#[tokio::test]
async fn looking_over_what_was_heard_is_remembered() {
    let user = user(None, |_| {});
    for is_on in [true, false] {
        user.assistant.send_modify(|view| view.reviews_speech = is_on);
        let saved = async {
            while user.settings.get().reviews_speech != is_on {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(5), saved).await.expect("it was not saved");
    }
}

#[tokio::test]
async fn minimal_mode_is_remembered() {
    let mut user = user(None, |_| {});
    for is_on in [true, false] {
        user.order(SetupOrder::UseMinimal(is_on));
        user.until(|view| view.minimal == is_on).await;
        assert_eq!(user.settings.get().minimal, is_on);
    }
}

#[tokio::test]
async fn the_end_of_the_first_run_can_be_heard() {
    let mut user = user(None, |_| {});
    user.order(SetupOrder::Finish);
    user.order(SetupOrder::UseScreen(Some("DP-2".into())));
    user.until(|view| view.screen.is_some()).await;
    assert_eq!(*user.played.lock().unwrap(), [Cue::Done]);
}

#[tokio::test]
async fn an_agent_of_ones_own_must_exist() {
    let mut user = user(None, |_| {});
    user.checked().await;
    user.order(SetupOrder::UseCustomAgent("nothing".into()));
    user.until(|view| view.message.as_deref() == Some("The command is not installed.")).await;
    assert!(user.settings.get().custom_agent.is_none());
    user.order(SetupOrder::UseCustomAgent("my-agent --acp".into()));
    user.until(|view| view.active().is_some_and(|agent| agent.id == "acp-custom")).await;
    assert_eq!(user.settings.get().custom_agent.as_deref(), Some("my-agent --acp"));
}

#[tokio::test]
async fn only_the_provider_in_use_keeps_running() {
    let mut user = user(Some("claude-subscription"), |agents| agents.set("claude-subscription", AgentStatus::Ready));
    user.checked().await;
    let log = user.agents.log.clone();
    let logged = async |count: usize| {
        for _ in 0..500 {
            if log.lock().unwrap().len() >= count {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("only {:?}", log.lock().unwrap());
    };
    logged(1).await;
    user.order(SetupOrder::UseAgent { id: "claude-subscription".into(), model: "better".into() });
    logged(3).await;
    user.order(SetupOrder::Quit);
    user.task.await.unwrap();
    assert_eq!(*log.lock().unwrap(), ["start other", "end other", "start better", "end better"]);
    assert!(user.view.has_changed().is_err(), "the interface must end with the setup");
}

#[tokio::test]
async fn a_voice_is_downloaded_once_at_a_time() {
    let mut user = user(None, |_| {});
    let (first, second) = (CATALOG[0].id, CATALOG[1].id);
    assert_eq!(user.view.borrow().voice().unwrap().id, first);
    for order in [SetupOrder::Download, SetupOrder::CancelDownload, SetupOrder::Download, SetupOrder::Download] {
        user.order(order);
    }
    user.until(|view| view.download == Download::Running(0.5)).await;
    user.order(SetupOrder::UseVoice(first));
    user.order(SetupOrder::UseMinimal(true));
    let view = user.until(|view| view.minimal).await;
    assert_eq!(view.download, Download::Running(0.5), "the same voice again changes nothing");
    user.order(SetupOrder::UseVoice(second));
    user.until(|view| view.download == Download::None && view.voice().unwrap().id == second).await;
    assert_eq!(user.hearer().0, second);
    user.order(SetupOrder::Download);
    user.until(|view| view.download == Download::Running(0.5)).await;
    user.voices.arrives.notify_one();
    user.until(SetupView::has_voice).await;
    assert_eq!((user.view.borrow().download.clone(), user.settings.get().voice.as_deref()), (Download::None, Some(second)));
}

fn chosen_service(view: &SetupView) -> &VoiceService {
    let VoiceKind::Service(service) = &view.voice().unwrap().kind else { panic!("no service is chosen") };
    service
}

#[tokio::test]
async fn a_speech_service_is_used_once_its_key_works_and_not_after_it_is_removed() {
    let mut user = user(None, |_| {});
    user.order(SetupOrder::UseVoice("groq"));
    let is_asked = |view: &SetupView| view.voice().unwrap().id == "groq" && !view.voice_connecting;
    assert!(!user.until(is_asked).await.has_voice(), "it needs a key");
    user.connect_voice("", "whisper-large-v3-turbo", "bad");
    let view = user.until(|view| view.voice_problem.is_some()).await;
    assert_eq!((view.voice_problem.as_deref(), view.has_voice()), (Some("Check your key."), false));
    user.connect_voice("", "whisper-large-v3-turbo", "good");
    let view = user.until(SetupView::has_voice).await;
    assert_eq!((view.voice_problem, view.voice_connecting), (None, false));
    assert_eq!(user.hearer(), ("groq", "whisper-large-v3-turbo".into()));

    user.order(SetupOrder::UseVoiceModel(" whisper-large-v3 ".into()));
    user.until(|view| view.has_voice() && chosen_service(view).model == "whisper-large-v3").await;
    assert_eq!(user.hearer(), ("groq", "whisper-large-v3".into()));
    user.order(SetupOrder::UseVoiceModel(String::new()));
    user.until(|view| view.has_voice() && chosen_service(view).model == "whisper-large-v3-turbo").await;

    user.order(SetupOrder::DisconnectVoice);
    let view = user.until(|view| !view.has_voice() && !view.voice_connecting).await;
    assert_eq!(view.voice().unwrap().id, "groq", "speech never goes to another one by itself");
    assert_eq!((user.hearer().0, user.voices.keys.lock().unwrap().len()), ("groq", 0));
}

#[tokio::test]
async fn a_connection_ends_when_another_voice_is_chosen() {
    let mut user = user(None, |_| {});
    user.order(SetupOrder::UseVoice("openai"));
    user.connect_voice("", "", "slow");
    user.until(|view| view.voice_connecting && view.voice().unwrap().id == "openai").await;
    user.order(SetupOrder::UseVoice("mistral"));
    user.until(|view| !view.voice_connecting && view.voice().unwrap().id == "mistral").await;
    user.voices.answers.notify_waiters();
    user.connect_voice("", "", "good");
    user.until(SetupView::has_voice).await;
    let names: Vec<_> = user.voices.keys.lock().unwrap().keys().cloned().collect();
    assert_eq!(names, ["voice-mistral https://api.mistral.ai/v1"]);
}

#[tokio::test]
async fn a_speech_server_of_ones_own_is_kept_by_its_address() {
    let mut user = user(None, |_| {});
    user.order(SetupOrder::UseVoice("other"));
    let view = user.until(|view| view.voice().unwrap().id == "other").await;
    assert_eq!((chosen_service(&view).address.as_deref(), view.has_voice()), (None, false));
    user.connect_voice("nas", "", "");
    user.until(|view| view.voice_problem.is_some()).await;
    user.connect_voice("http://nas:8000/v1/", "parakeet", "good");
    let view = user.until(SetupView::has_voice).await;
    assert_eq!(chosen_service(&view).address.as_deref(), Some("http://nas:8000/v1"));
    assert_eq!(user.hearer(), ("other", "parakeet".into()));
    let settings = user.settings.get();
    assert_eq!((settings.voice.as_deref(), settings.voice_address.as_deref()), (Some("other"), Some("http://nas:8000/v1")));

    user.order(SetupOrder::DisconnectVoice);
    user.until(|view| !view.has_voice() && chosen_service(view).address.is_none()).await;
    for _ in 0..500 {
        if user.voices.keys.lock().unwrap().is_empty() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the key is still there");
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn superwhisper_is_offered_once_it_is_installed_and_says_its_mode() {
    let mut user = user(None, |_| {});
    let offers = |view: &SetupView| view.voices.iter().any(|voice| voice.id == "superwhisper");
    assert!(!offers(&user.view.borrow()));
    *user.voices.has_superwhisper.lock().unwrap() = true;
    *user.voices.superwhisper_mode.lock().unwrap() = Some(Mode::Cloud);
    user.assistant.send_modify(|view| view.page = Some(Page::Access));
    user.until(offers).await;
    user.order(SetupOrder::UseVoice("superwhisper"));
    let is_cloud = |view: &SetupView| match view.voice().unwrap().kind {
        VoiceKind::Superwhisper { is_cloud } => is_cloud,
        _ => None,
    };
    let view = user.until(|view| is_cloud(view) == Some(true)).await;
    assert!(view.has_voice() && user.hearer().0 == "superwhisper");
    // The user changes it in Superwhisper while the page is open.
    *user.voices.superwhisper_mode.lock().unwrap() = Some(Mode::Offline);
    user.until(|view| is_cloud(view) == Some(false)).await;
}

#[tokio::test]
async fn notes_can_be_kept_and_forgotten() {
    let mut user = user(None, |_| {});
    let remember = |kind, name: &str, text: &str| SetupOrder::Remember { kind, name: name.into(), text: text.into() };
    user.order(remember(NoteKind::Task, "Step", "Three"));
    user.until(|view| view.note_problem.is_some()).await;
    user.order(remember(NoteKind::Preference, "Browser", "Firefox"));
    user.until(|view| view.notes.len() == 1 && view.note_problem.is_none()).await;
    let task = user.memory.create_task("Invoices", TaskState::Active, "").unwrap();
    user.order(remember(NoteKind::Task, "Step", "Three"));
    let view = user.until(|view| view.notes.len() == 2).await;
    assert_eq!(view.notes[1].scope, MemoryScope::Task(task.id));
    user.order(SetupOrder::Forget(view.notes[1].id.clone()));
    user.until(|view| view.notes.len() == 1).await;

    // The assistant takes one while it works.
    user.memory.upsert_note(MemoryScope::Global, "Printer", "On the second floor").unwrap();
    user.assistant.send_modify(|view| view.page = Some(Page::Memory));
    user.until(|view| view.notes.len() == 2).await;
    user.order(SetupOrder::ForgetAll(NoteKind::General));
    user.until(|view| view.notes.len() == 1).await;
}

#[tokio::test]
async fn words_are_kept_in_one_spelling() {
    let mut user = user(None, |_| {});
    let word = |name: &str, heard: &str| SetupOrder::Remember { kind: NoteKind::Word, name: name.into(), text: heard.into() };
    user.order(word("Github", ""));
    user.until(|view| view.notes.len() == 1).await;
    user.order(word("GitHub", "Get up, git tub"));
    let view = user.until(|view| view.notes.iter().any(|note| note.key == "GitHub")).await;
    assert_eq!((view.notes.len(), view.notes[0].content.as_str()), (1, "get up, git tub"));
    // The new spelling wins over a deleted one.
    user.order(SetupOrder::Forget(view.notes[0].id.clone()));
    user.order(word("github", ""));
    user.order(SetupOrder::RestoreNotes);
    let view = user.until(|view| view.forgotten.is_empty() && !view.notes.is_empty() && view.notes[0].key == "github").await;
    assert_eq!(view.notes.len(), 1);
    user.order(word("Cancel culture", "cancel"));
    let view = user.until(|view| view.note_problem.is_some()).await;
    assert_eq!(view.notes.len(), 1);
}

#[tokio::test]
async fn deleted_notes_come_back_until_the_page_is_left() {
    let mut user = user(None, |_| {});
    for (key, text) in [("Printer", "Second floor"), ("Browser", "Firefox")] {
        user.memory.upsert_note(MemoryScope::Global, key, text).unwrap();
    }
    user.assistant.send_modify(|view| view.page = Some(Page::Memory));
    user.until(|view| view.notes.len() == 2).await;
    for id in user.memory.notes(None).unwrap().into_iter().map(|note| note.id) {
        user.order(SetupOrder::Forget(id));
    }
    user.until(|view| view.notes.is_empty() && view.forgotten.len() == 2).await;
    // A newer note wins over the deleted one with its name.
    user.memory.upsert_note(MemoryScope::Global, "Browser", "Chromium").unwrap();
    user.order(SetupOrder::RestoreNotes);
    let view = user.until(|view| view.forgotten.is_empty() && view.notes.len() == 2).await;
    let text = |key: &str| view.notes.iter().find(|note| note.key == key).unwrap().content.clone();
    assert_eq!((text("Printer").as_str(), text("Browser").as_str()), ("Second floor", "Chromium"));

    user.order(SetupOrder::ForgetAll(NoteKind::General));
    user.until(|view| view.forgotten.len() == 2).await;
    user.assistant.send_modify(|view| view.page = Some(Page::Composer));
    user.until(|view| view.forgotten.is_empty()).await;
    user.order(SetupOrder::RestoreNotes);
    user.order(SetupOrder::MoveBar(Position::TopCenter));
    let view = user.until(|view| view.position == Position::TopCenter).await;
    assert!(view.notes.is_empty(), "they are gone for good");
}

#[tokio::test]
async fn the_history_grows_while_its_page_is_open_and_can_be_cleared() {
    let mut user = user(None, |_| {});
    user.memory.log(LogKind::Heard, "Open the draft", "", None).unwrap();
    user.assistant.send_modify(|view| view.page = Some(Page::History));
    user.until(|view| view.history.len() == 1).await;
    user.memory.log(LogKind::Action, "Opened KWrite", "", None).unwrap();
    user.assistant.send_modify(|view| view.state = AssistantState::Verifying);
    let view = user.until(|view| view.history.len() == 2).await;
    assert_eq!(view.history[0].text, "Opened KWrite", "the latest is first");
    user.order(SetupOrder::ClearHistory);
    user.until(|view| view.history.is_empty()).await;
    assert!(user.memory.action_log().unwrap().is_empty());
}

fn installed(id: &str, name: &str) -> Application {
    Application { id: id.into(), names: vec![name.into()], command: vec![id.into()], window_class: None }
}

#[tokio::test]
async fn apps_are_paused_at_once_and_until_the_user_resumes_them() {
    let mut user = user(None, |_| {});
    user.assistant.send_modify(|view| view.page = Some(Page::Access));
    let names = |apps: &[App]| apps.iter().map(|app| app.name.clone()).collect::<Vec<_>>();
    let view = user.until(|view| !view.apps.is_empty()).await;
    assert_eq!(names(&view.apps), ["Firefox", "Slack"]);

    user.order(SetupOrder::PauseApp("slack".into()));
    let view = user.until(|view| !view.paused_apps.is_empty()).await;
    assert_eq!((names(&view.paused_apps), names(&view.apps)), (vec!["Slack".into()], vec!["Firefox".into()]));
    assert_eq!(user.paused.borrow()[0].id, "slack", "the desktop knows it");
    let kept = SettingsFile::open(user._folder.path().join("settings.json")).get().paused_apps;
    assert_eq!(kept, *user.paused.borrow());

    user.order(SetupOrder::ResumeApp("slack".into()));
    let view = user.until(|view| view.paused_apps.is_empty()).await;
    assert_eq!(view.apps.len(), 2);
    assert!(user.paused.borrow().is_empty() && user.settings.get().paused_apps.is_empty());
}

#[tokio::test]
async fn choices_are_kept() {
    let mut user = user(None, |_| {});
    user.order(SetupOrder::MoveBar(Position::TopCenter));
    user.order(SetupOrder::Finish);
    user.until(|view| view.position == Position::TopCenter).await;
    user.assistant.send_modify(|view| view.remembers_sharing = false);
    for _ in 0..500 {
        let settings = user.settings.get();
        if settings.is_set_up && !settings.remembers_sharing && settings.position == Position::TopCenter {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the settings were not saved");
}

#[tokio::test]
async fn new_keys_are_kept_once_the_system_gives_them() {
    let mut user = user(None, |_| {});
    user.grant_all_but("");
    user.until(|view| view.shortcuts.len() == Hotkey::ALL.len()).await;

    user.order(SetupOrder::RecordShortcut);
    assert!(user.wanted().await.is_empty(), "the old keys do nothing while the user presses new ones");
    user.use_keys(Hotkey::Voice, Some("alt+space"));
    assert_eq!(user.wanted().await[0], "alt+space");
    assert!(user.settings.get().shortcuts.is_empty(), "the system has not given them yet");
    user.grant_all_but("");
    user.until(|view| view.shortcuts[0].keys == "ALT+SPACE").await;
    assert_eq!(shortcuts::chosen(&user.settings.get())[0], (Hotkey::Voice, "alt+space".into()));

    user.use_keys(Hotkey::Voice, None);
    assert_eq!(user.wanted().await[0], Hotkey::Voice.default_keys());
    user.grant_all_but("");
    user.until(|view| view.shortcuts[0].keys == Hotkey::Voice.default_keys().to_uppercase()).await;
    assert!(user.settings.get().shortcuts.is_empty(), "a later version may have other default keys");
}

#[tokio::test]
async fn keys_that_are_taken_leave_the_old_ones() {
    let mut user = user(None, |_| {});
    user.grant_all_but("");
    let before = user.until(|view| view.shortcuts.len() == Hotkey::ALL.len()).await.shortcuts;

    user.use_keys(Hotkey::Stop, Some("super+l"));
    assert_eq!(user.wanted().await[2], "super+l");
    user.grant_all_but("super+l");
    let view = user.until(|view| view.shortcut_problem.is_some()).await;
    assert_eq!(view.shortcut_problem.unwrap(), "SUPER+L is taken by the desktop or another program. Choose other keys.");
    assert_eq!(user.wanted().await[2], Hotkey::Stop.default_keys());
    user.grant_all_but("super+l");

    // The keys of another shortcut are not even asked for.
    user.use_keys(Hotkey::Stop, Some(Hotkey::Voice.default_keys()));
    let own = format!("{} is already the shortcut for voice.", Hotkey::Voice.default_keys().to_uppercase());
    let view = user.until(|view| view.shortcut_problem.as_ref() == Some(&own)).await;
    assert_eq!(user.wanted().await[2], Hotkey::Stop.default_keys());
    assert_eq!(view.shortcuts, before);
    assert!(user.settings.get().shortcuts.is_empty());
    user.order(SetupOrder::RecordShortcut);
    user.until(|view| view.shortcut_problem.is_none()).await;
}

#[tokio::test]
async fn keys_without_an_answer_are_given_up_when_the_user_presses_others() {
    let mut user = user(None, |_| {});
    user.grant_all_but("");
    user.until(|view| view.shortcuts.len() == Hotkey::ALL.len()).await;
    user.use_keys(Hotkey::Voice, Some("super+l"));
    assert_eq!(user.wanted().await[0], "super+l");

    user.order(SetupOrder::RecordShortcut);
    assert!(user.wanted().await.is_empty());
    user.order(SetupOrder::KeepShortcuts);
    assert_eq!(user.wanted().await[0], Hotkey::Voice.default_keys());
}

#[tokio::test]
async fn a_new_version_arrives_by_itself_and_starts_when_the_user_wants() {
    let mut user = updating(Way::ByItself, Ok(Some(Release::of("9.0.0"))));
    let ready = Update::Ready { version: "9.0.0".into(), note: None };
    user.until(|view| view.update == ready).await;
    assert!(user.notifications.lock().unwrap().is_empty(), "the next start installs it");
    user.order(SetupOrder::InstallUpdate);
    assert_eq!(user.task.await.unwrap(), End::Replaced);
}

#[tokio::test]
async fn the_user_is_told_once_about_a_version_that_needs_them() {
    let mut user = updating(Way::Asking("Password."), Ok(Some(Release::of("9.0.0"))));
    let ready = Update::Ready { version: "9.0.0".into(), note: Some("Password.") };
    user.until(|view| view.update == ready).await;
    *user.updates.installs.lock().unwrap() = false;
    user.order(SetupOrder::InstallUpdate);
    user.until(|view| view.update == Update::Failed("Request dismissed".into())).await;
    user.order(SetupOrder::CheckForUpdates);
    user.until(|view| view.update == ready).await;
    assert_eq!(*user.notifications.lock().unwrap(), ["Skyplane 9.0.0 is out. Install it in Settings → General."]);
    user.order(SetupOrder::Quit);
    assert_eq!(user.task.await.unwrap(), End::Quit);
}

#[tokio::test]
async fn a_version_that_cannot_be_installed_here_is_only_announced() {
    let mut user = updating(Way::ByHand, Ok(Some(Release::of("9.0.0"))));
    user.until(|view| view.update == Update::Out("9.0.0".into())).await;
    assert_eq!(user.notifications.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn without_automatic_updates_skyplane_looks_only_when_asked() {
    let mut user = updating(Way::ByItself, Ok(None));
    user.until(|view| view.update == Update::Latest).await;
    user.order(SetupOrder::UseAutomaticUpdates(false));
    user.until(|view| !view.automatic_updates).await;
    assert!(!user.settings.get().automatic_updates);
    *user.updates.found.lock().unwrap() = Err("GitHub is gone".into());
    user.order(SetupOrder::CheckForUpdates);
    user.until(|view| view.update == Update::Failed("GitHub is gone".into())).await;
}

#[tokio::test]
async fn nobody_hears_of_a_search_that_failed_unless_they_asked() {
    let mut user = updating(Way::ByItself, Err("GitHub is gone".into()));
    user.checked().await;
    user.updates.looked.notified().await;
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    assert_eq!(user.view.borrow().update, Update::Unknown);
}

#[tokio::test]
async fn a_release_that_was_taken_back_is_not_offered_any_more() {
    let mut user = updating(Way::ByItself, Ok(Some(Release::of("9.0.0"))));
    user.until(|view| matches!(view.update, Update::Ready { .. })).await;
    *user.updates.found.lock().unwrap() = Ok(None);
    user.order(SetupOrder::CheckForUpdates);
    user.until(|view| view.update == Update::Latest).await;
    user.order(SetupOrder::InstallUpdate);
    user.order(SetupOrder::Quit);
    assert_eq!(user.task.await.unwrap(), End::Quit);
}

#[tokio::test]
async fn a_release_that_was_taken_back_does_not_return_when_a_lower_one_cannot_be_downloaded() {
    let mut user = updating(Way::ByItself, Ok(Some(Release::of("9.2.0"))));
    user.until(|view| matches!(view.update, Update::Ready { .. })).await;
    *user.updates.found.lock().unwrap() = Ok(Some(Release::of("9.1.0")));
    *user.updates.arrives.lock().unwrap() = false;
    // Turned off and on, it looks again without being asked.
    user.order(SetupOrder::UseAutomaticUpdates(false));
    user.order(SetupOrder::UseAutomaticUpdates(true));
    user.until(|view| view.update == Update::Unknown).await;
}
