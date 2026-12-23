use super::agents::{Agents, Checked};
use super::voices::{Progress, Voices};
use super::{Parts, Setup};
use crate::settings::{Agent as Choice, SettingsFile};
use async_trait::async_trait;
use cg_core::assistant::{Cue, Order, Page, View};
use cg_core::capabilities::{AuthMode, ProviderCapabilities, ProviderHealth};
use cg_core::memory::{MemoryScope, MemoryStore, TaskState};
use cg_core::models::{ModelDecision, TurnContext};
use cg_core::ports::{ChunkHandler, ModelProvider, ProviderError};
use cg_speech::models::{CATALOG, VoiceModel};
use cg_ui::placement::Position;
use cg_ui::setup::{AgentStatus, Download, NoteKind, SetupOrder, SetupView};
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
    selected: Mutex<Option<&'static str>>,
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
    fn select(&self, model: &'static VoiceModel) {
        *self.selected.lock().unwrap() = Some(model.id);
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

struct User {
    agents: Arc<FakeAgents>,
    voices: Arc<FakeVoices>,
    memory: Arc<MemoryStore>,
    settings: Arc<SettingsFile>,
    assistant: watch::Sender<View>,
    orders: mpsc::UnboundedSender<SetupOrder>,
    given: mpsc::UnboundedReceiver<Order>,
    played: Arc<Mutex<Vec<Cue>>>,
    view: watch::Receiver<SetupView>,
    task: JoinHandle<()>,
    _folder: TempDir,
}

/// Starts the setup of a user who has this agent, or is new.
fn user(agent: Option<&str>, prepare: impl FnOnce(&FakeAgents)) -> User {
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
    let (mut setup, view) = Setup::new(Parts {
        settings: settings.clone(),
        agents: agents.clone(),
        voices: voices.clone(),
        memory: memory.clone(),
        current_task: Box::new(|| None),
        assistant: assistant.subscribe(),
        assistant_orders,
        return_focus: Box::new(|| {}),
        play: Box::new(move |cue| heard.lock().unwrap().push(cue)),
    });
    let (orders, mut inbox) = mpsc::unbounded_channel();
    let task = tokio::spawn(async move {
        setup.run(&mut inbox).await;
        setup.close().await;
    });
    User { agents, voices, memory, settings, assistant, orders, given, played, view, task, _folder: folder }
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
    user.order(SetupOrder::UseVoice(second));
    user.until(|view| view.download == Download::None && view.voice().unwrap().id == second).await;
    assert_eq!(*user.voices.selected.lock().unwrap(), Some(second));
    user.order(SetupOrder::Download);
    user.until(|view| view.download == Download::Running(0.5)).await;
    user.voices.arrives.notify_one();
    user.until(SetupView::has_voice).await;
    assert_eq!((user.view.borrow().download.clone(), user.settings.get().voice.as_deref()), (Download::None, Some(second)));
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
