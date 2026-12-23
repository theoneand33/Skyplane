//! What stands behind the settings: the model providers, the voice models and the memory.
//!
//! One task owns the [`SetupView`] and carries out the [`SetupOrder`]s. Slower work comes back as
//! messages; those that belong to something the user has replaced or cancelled since are dropped.

pub mod agents;
#[cfg(test)]
mod tests;
pub mod voices;

use crate::settings::{Agent as Choice, SettingsFile};
use agents::{Agents, Checked};
use cg_core::assistant::{Cue, Order, Page, View};
use cg_core::memory::{MemoryError, MemoryScope, MemoryStore, Note};
use cg_core::onboarding::{AgentStep, CatalogEntry, agent_step};
use cg_core::ports::ModelProvider;
use cg_providers::registry::CUSTOM;
use cg_speech::models::{CATALOG, VoiceModel};
use cg_ui::setup::{Agent, AgentKind, AgentStatus, Download, NoteKind, SetupOrder, SetupView, Shortcut, VoiceChoice};
use std::future::Future;
use std::sync::Arc;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use voices::Voices;

const CHECKING: &str = "Checking the agents…";

/// What the setup works with.
pub struct Parts {
    pub settings: Arc<SettingsFile>,
    pub agents: Arc<dyn Agents>,
    pub voices: Arc<dyn Voices>,
    pub memory: Arc<MemoryStore>,
    /// The task the assistant is at, whose notes are shown.
    pub current_task: Box<dyn Fn() -> Option<i64> + Send + Sync>,
    pub assistant: watch::Receiver<View>,
    pub assistant_orders: mpsc::UnboundedSender<Order>,
    pub return_focus: Box<dyn Fn() + Send + Sync>,
    /// Plays a sound and returns at once.
    pub play: Box<dyn Fn(Cue) + Send + Sync>,
}

enum Message {
    /// The numbers tell which check, choice, connection or download the message belongs to.
    Checked(u64, Vec<Checked>),
    /// The provider, and why it cannot be used yet.
    Provider(u64, Option<Arc<dyn ModelProvider>>, Option<String>),
    Connected(u64, String, Result<(), String>),
    KeyRemoved(String, Result<(), String>),
    Arrived(u64, f32),
    Downloaded(u64, Result<(), String>),
    Shortcuts(Vec<Shortcut>),
}

/// Something that goes on until it is replaced.
#[derive(Default)]
struct Job {
    number: u64,
    task: Option<JoinHandle<()>>,
}

impl Job {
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
    checked: Vec<Checked>,
    provider: Option<Arc<dyn ModelProvider>>,
    check: Job,
    choice: Job,
    connection: Job,
    download: Job,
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
        let view =
            SetupView { position: settings.position, screen: settings.screen, minimal: settings.minimal, ..SetupView::default() };
        let (shown, seen) = watch::channel(view.clone());
        let mut setup = Self {
            parts,
            view,
            shown,
            messages,
            mail,
            checked: Vec::new(),
            provider: None,
            check: Job::default(),
            choice: Job::default(),
            connection: Job::default(),
            download: Job::default(),
        };
        setup.order(Order::UseProvider(None));
        if let Some(choice) = settings.agent {
            setup.use_agent(choice);
        }
        setup.list_agents();
        setup.list_voices();
        setup.list_notes();
        setup.check();
        setup.publish();
        (setup, seen)
    }

    pub fn shortcuts(&self) -> ShortcutsSender {
        ShortcutsSender(self.messages.clone())
    }

    /// Carries out orders until the user quits.
    pub async fn run(&mut self, orders: &mut mpsc::UnboundedReceiver<SetupOrder>) {
        let mut page = None;
        loop {
            tokio::select! {
                order = orders.recv() => match order {
                    Some(SetupOrder::Quit) | None => return,
                    Some(order) => self.obey(order),
                },
                Some(message) = self.mail.recv() => self.receive(message),
                Ok(()) = self.parts.assistant.changed() => {
                    let before = page;
                    let remembers_sharing;
                    {
                        let view = self.parts.assistant.borrow_and_update();
                        (page, remembers_sharing) = (view.page, view.remembers_sharing);
                    }
                    if remembers_sharing != self.parts.settings.get().remembers_sharing {
                        self.parts.settings.change(|settings| settings.remembers_sharing = remembers_sharing);
                    }
                    if before != page && (page == Some(Page::Memory) || before == Some(Page::Memory)) {
                        self.view.note_problem = None;
                        // What the user deleted is gone for good once they leave the page.
                        self.view.forgotten.clear();
                        // The assistant takes notes too.
                        self.list_notes();
                    }
                }
            }
            self.publish();
        }
    }

    /// Ends the provider's process.
    pub async fn close(&mut self) {
        self.choice.stop();
        if let Some(provider) = self.provider.take() {
            provider.shutdown().await;
        }
    }

    fn obey(&mut self, order: SetupOrder) {
        match order {
            SetupOrder::Refresh => {
                self.view.message = Some(CHECKING.into());
                self.check();
            }
            SetupOrder::UseAgent { id, model } => {
                self.view.message = Some(format!("Now using {model}"));
                self.use_agent(Choice { id, model });
                self.list_agents();
            }
            SetupOrder::UseCustomAgent(command) => {
                let (agents, settings) = (self.parts.agents.clone(), self.parts.settings.clone());
                self.connect(CUSTOM, "Looking for the agent…".into(), async move {
                    agents.add(&command).await?;
                    settings.change(|settings| settings.custom_agent = Some(command));
                    Ok(())
                });
            }
            SetupOrder::SignIn(id) => {
                let message = format!("Finish signing in to {}. Its own command keeps your credentials.", self.name(&id));
                let agents = self.parts.agents.clone();
                let agent = id.clone();
                self.connect(&id, message, async move { agents.sign_in(&agent).await });
            }
            SetupOrder::CancelConnecting => self.cancel_connecting(),
            SetupOrder::SaveKey { id, key } => {
                let message = format!("Checking {} access…", self.name(&id));
                let agents = self.parts.agents.clone();
                let agent = id.clone();
                self.connect(&id, message, async move { agents.save_key(&agent, &key).await });
            }
            SetupOrder::RemoveKey(id) => {
                if self.view.connecting.as_ref() == Some(&id) {
                    self.cancel_connecting();
                }
                let (agents, messages) = (self.parts.agents.clone(), self.messages.clone());
                tokio::spawn(async move {
                    let removed = agents.remove_key(&id).await;
                    let _ = messages.send(Message::KeyRemoved(id, removed));
                });
            }
            SetupOrder::UseVoice(id) => {
                self.cancel_download();
                let model = VoiceModel::find(Some(id));
                self.parts.settings.change(|settings| settings.voice = Some(model.id.into()));
                self.parts.voices.select(model);
                self.list_voices();
            }
            SetupOrder::Download => self.download(),
            SetupOrder::CancelDownload => self.cancel_download(),
            SetupOrder::MoveBar(position) => {
                self.view.position = position;
                self.parts.settings.change(|settings| settings.position = position);
            }
            SetupOrder::UseScreen(screen) => {
                self.view.screen.clone_from(&screen);
                self.parts.settings.change(|settings| settings.screen = screen);
            }
            SetupOrder::UseMinimal(minimal) => {
                self.view.minimal = minimal;
                self.parts.settings.change(|settings| settings.minimal = minimal);
            }
            SetupOrder::Remember { kind, name, text } => {
                let saved = match self.scope(kind) {
                    Some(scope) => self.parts.memory.upsert_note(scope, &name, &text).map_err(|error| error.to_string()),
                    None => Err("There is no task yet to keep this note with. Save it as General instead.".into()),
                };
                self.noted(saved);
            }
            SetupOrder::Forget(id) => {
                self.forget(|memory| memory.forget_note(&id));
            }
            SetupOrder::ForgetAll(kind) => {
                if let Some(scope) = self.scope(kind) {
                    self.forget(|memory| memory.clear_scope(scope));
                }
            }
            SetupOrder::RestoreNotes => self.restore_notes(),
            SetupOrder::Finish => {
                self.parts.settings.change(|settings| settings.is_set_up = true);
                (self.parts.play)(Cue::Done);
            }
            SetupOrder::ReturnFocus => (self.parts.return_focus)(),
            // It ends `run`.
            SetupOrder::Quit => {}
        }
    }

    fn receive(&mut self, message: Message) {
        match message {
            Message::Checked(number, checked) if number == self.check.number => self.agents_checked(checked),
            Message::Provider(number, provider, problem) if number == self.choice.number => {
                let before = std::mem::replace(&mut self.provider, provider);
                self.order(Order::UseProvider(self.provider.clone()));
                if problem.is_some() {
                    self.view.message = problem;
                }
                let provider = self.provider.clone();
                tokio::spawn(async move {
                    if let Some(before) = before {
                        before.shutdown().await;
                    }
                    if let Some(provider) = provider {
                        provider.warm_up().await;
                    }
                });
            }
            Message::Connected(number, id, result) if number == self.connection.number => {
                self.view.connecting = None;
                match result {
                    Ok(()) => self.connected(id),
                    Err(problem) => self.view.message = Some(problem),
                }
            }
            Message::KeyRemoved(id, Ok(())) => {
                self.view.message = Some(format!("Removed the {} key from the {}.", self.name(&id), cg_core::system::KEYRING));
                if let Some(choice) = self.choice().filter(|choice| choice.id == id) {
                    self.order(Order::Stop);
                    self.use_agent(choice);
                }
                self.check();
            }
            Message::KeyRemoved(_, Err(problem)) => self.view.message = Some(problem),
            Message::Arrived(number, share) if number == self.download.number => self.view.download = Download::Running(share),
            Message::Downloaded(number, result) if number == self.download.number => {
                // The last step of the first-run setup.
                if result.is_ok() && !self.parts.settings.get().is_set_up {
                    (self.parts.play)(Cue::Done);
                }
                self.view.download = result.map_or_else(Download::Failed, |()| Download::None);
                self.list_voices();
            }
            Message::Shortcuts(shortcuts) => self.view.shortcuts = shortcuts,
            // Replaced or cancelled.
            Message::Checked(..)
            | Message::Provider(..)
            | Message::Connected(..)
            | Message::Arrived(..)
            | Message::Downloaded(..) => {}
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

    fn order(&self, order: Order) {
        // The assistant is gone only while the program ends.
        let _ = self.parts.assistant_orders.send(order);
    }

    // Agents

    fn choice(&self) -> Option<Choice> {
        self.parts.settings.get().agent
    }

    fn name(&self, id: &str) -> String {
        self.view.agents.iter().find(|agent| agent.id == id).map_or_else(|| id.to_owned(), |agent| agent.name.clone())
    }

    fn list_agents(&mut self) {
        let choice = self.choice();
        let agents = self.parts.agents.list().into_iter().map(|listed| {
            let checked = self.checked.iter().find(|checked| checked.health.provider_id == listed.provider_id);
            let known = checked.map_or(&listed, |checked| &checked.health.capabilities);
            let choice = choice.as_ref().filter(|choice| choice.id == listed.provider_id);
            let model = choice.map_or(&known.default_model, |choice| &choice.model).clone();
            let mut models = known.available_models.clone();
            if !models.contains(&model) {
                models.insert(0, model.clone());
            }
            Agent {
                name: agents::name(&listed),
                kind: agents::kind(&listed),
                status: checked.map_or(AgentStatus::Checking, |checked| checked.status),
                models,
                model,
                active: choice.is_some(),
                id: listed.provider_id,
            }
        });
        self.view.agents = agents.collect();
    }

    fn check(&mut self) {
        self.check.stop();
        let (number, agents, messages) = (self.check.number, self.parts.agents.clone(), self.messages.clone());
        self.check.task = Some(tokio::spawn(async move {
            let _ = messages.send(Message::Checked(number, agents.check().await));
        }));
    }

    fn agents_checked(&mut self, checked: Vec<Checked>) {
        self.checked = checked;
        self.list_agents();
        if self.view.message.as_deref() == Some(CHECKING) {
            self.view.message = None;
        }
        let unclear = self.checked.iter().find(|checked| checked.status == AgentStatus::Unclear);
        if let Some(checked) = unclear.filter(|_| self.view.message.is_none()) {
            let name = self.name(&checked.health.provider_id);
            self.view.message = Some(format!("{name} could not be checked: {}", checked.health.reason));
        }
        let catalog = self.view.agents.iter().filter(|agent| agent.kind == AgentKind::Subscription);
        let entry =
            |agent: &Agent| CatalogEntry { id: agent.id.clone(), title: agent.name.clone(), models: agent.models.clone() };
        let healths: Vec<_> = self.checked.iter().map(|checked| checked.health.clone()).collect();
        self.view.detected = Some(match agent_step(Some(&healths), &catalog.map(entry).collect::<Vec<_>>(), false) {
            AgentStep::Detected(detected) => detected,
            AgentStep::Checking | AgentStep::Manual => Vec::new(),
        });
        self.replace_agent();
    }

    /// Goes on with another subscription if the user is signed out of theirs. Never away from a
    /// service they chose, and not before they have made a first choice.
    fn replace_agent(&mut self) {
        let may_replace = self.view.active().is_none_or(|agent| {
            matches!(agent.kind, AgentKind::Subscription | AgentKind::Custom)
                && !matches!(agent.status, AgentStatus::Ready | AgentStatus::Checking | AgentStatus::Unclear)
        });
        if !may_replace || self.view.connecting.is_some() || !self.parts.settings.get().is_set_up {
            return;
        }
        let ready = |agent: &&Agent| agent.kind == AgentKind::Subscription && agent.status == AgentStatus::Ready;
        if let Some(agent) = self.view.agents.iter().find(ready) {
            self.use_agent(Choice { id: agent.id.clone(), model: agent.model.clone() });
            self.list_agents();
        }
    }

    fn use_agent(&mut self, choice: Choice) {
        self.parts.settings.change(|settings| settings.agent = Some(choice.clone()));
        self.choice.stop();
        let (number, agents, messages) = (self.choice.number, self.parts.agents.clone(), self.messages.clone());
        self.choice.task = Some(tokio::spawn(async move {
            let provider = agents.provider(&choice.id, &choice.model).await;
            let problem = match &provider {
                None => Some("This agent is not available any more. Choose another one.".into()),
                Some(provider) => {
                    let capabilities = provider.capabilities();
                    let needs_key = agents::kind(&capabilities) == AgentKind::Key;
                    let is_missing = needs_key && !provider.health_check().await.is_ready();
                    is_missing
                        .then(|| format!("{} disconnected. Choose another agent or reconnect.", agents::name(&capabilities)))
                }
            };
            let _ = messages.send(Message::Provider(number, provider, problem));
        }));
    }

    /// Runs one attempt to connect an agent. It replaces an earlier one.
    fn connect(&mut self, id: &str, message: String, work: impl Future<Output = Result<(), String>> + Send + 'static) {
        self.connection.stop();
        self.view.connecting = Some(id.to_owned());
        self.view.message = Some(message);
        let (number, id, messages) = (self.connection.number, id.to_owned(), self.messages.clone());
        self.connection.task = Some(tokio::spawn(async move {
            let result = work.await;
            let _ = messages.send(Message::Connected(number, id, result));
        }));
    }

    fn cancel_connecting(&mut self) {
        self.connection.stop();
        self.view.connecting = None;
        self.view.message = None;
    }

    fn connected(&mut self, id: String) {
        // A custom agent is in the list only now.
        self.list_agents();
        let Some(agent) = self.view.agents.iter().find(|agent| agent.id == id) else { return };
        let (model, kind) = (agent.model.clone(), agent.kind);
        self.view.message = Some(format!("Connected {}.", agent.name));
        // A key is saved only once it works. The check of all agents takes longer.
        let saved = self.checked.iter_mut().find(|checked| kind == AgentKind::Key && checked.health.provider_id == id);
        if let Some(saved) = saved {
            saved.status = AgentStatus::Ready;
        }
        self.use_agent(Choice { id, model });
        self.list_agents();
        self.check();
    }

    // Voices

    fn list_voices(&mut self) {
        let chosen = self.voice();
        let voice = |model: &VoiceModel| VoiceChoice {
            id: model.id,
            name: model.name,
            short_name: model.short_name,
            badge: model.badge,
            size: model.size_label,
            installed: self.parts.voices.is_installed(model),
            chosen: model.id == chosen.id,
        };
        self.view.voices = CATALOG.iter().map(voice).collect();
    }

    fn voice(&self) -> &'static VoiceModel {
        VoiceModel::find(self.parts.settings.get().voice.as_deref())
    }

    fn download(&mut self) {
        if matches!(self.view.download, Download::Running(_)) {
            return;
        }
        let previous = self.download.stop();
        let model = self.voice();
        self.view.download = Download::Running(0.0);
        let (number, voices, messages) = (self.download.number, self.parts.voices.clone(), self.messages.clone());
        self.download.task = Some(tokio::spawn(async move {
            // Two at once would write to the same file.
            if let Some(previous) = previous {
                let _ = previous.await;
            }
            let arrived = messages.clone();
            let progress = Box::new(move |share| {
                let _ = arrived.send(Message::Arrived(number, share));
            });
            let result = voices.download(model, progress).await;
            let _ = messages.send(Message::Downloaded(number, result));
        }));
    }

    fn cancel_download(&mut self) {
        // The next download waits for the end of this one.
        self.download.number += 1;
        if let Some(task) = &self.download.task {
            task.abort();
        }
        self.view.download = Download::None;
    }

    // Memory

    fn scope(&self, kind: NoteKind) -> Option<MemoryScope> {
        match kind {
            NoteKind::Preference => Some(MemoryScope::Preference),
            NoteKind::General => Some(MemoryScope::Global),
            NoteKind::Task => {
                let latest = || Some(self.parts.memory.recent_tasks(1).ok()?.first()?.id);
                (self.parts.current_task)().or_else(latest).map(MemoryScope::Task)
            }
        }
    }

    /// Deletes notes, and keeps all that went away until the user leaves the page.
    fn forget(&mut self, delete: impl FnOnce(&MemoryStore) -> Result<(), MemoryError>) {
        // The assistant may have added some since.
        self.list_notes();
        let before = self.view.notes.clone();
        let deleted = delete(&self.parts.memory).map_err(|error| error.to_string());
        self.noted(deleted);
        let is_gone = |note: &Note| !self.view.notes.iter().any(|kept| kept.id == note.id);
        let gone: Vec<_> = before.into_iter().filter(is_gone).collect();
        // The latest are first, as in the list.
        self.view.forgotten.splice(..0, gone);
    }

    fn restore_notes(&mut self) {
        self.list_notes();
        let mut restored = Ok(());
        // They are listed newest first, and each becomes the newest again.
        while let Some(note) = self.view.forgotten.last() {
            // One written under the same name since then is what the user wants now.
            let is_replaced = self.view.notes.iter().any(|kept| kept.scope == note.scope && kept.key == note.key);
            if !is_replaced {
                restored = self.parts.memory.upsert_note(note.scope, &note.key, &note.content).map_err(|error| error.to_string());
            }
            if restored.is_err() {
                break;
            }
            self.view.forgotten.pop();
        }
        self.noted(restored);
    }

    fn noted(&mut self, result: Result<(), String>) {
        self.view.note_problem = result.err();
        self.list_notes();
    }

    fn list_notes(&mut self) {
        let scopes: Vec<_> = NoteKind::ALL.into_iter().filter_map(|kind| self.scope(kind)).collect();
        let notes: Result<Vec<_>, _> = scopes.into_iter().map(|scope| self.parts.memory.notes(Some(scope))).collect();
        match notes {
            Ok(notes) => self.view.notes = notes.concat(),
            Err(error) => self.view.note_problem = Some(error.to_string()),
        }
    }
}
