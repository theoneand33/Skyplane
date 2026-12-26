//! The agents: which there are, which one is in use, and how the user connects them.

use super::agents::{self, Checked};
use super::{Job, Message, Setup};
use crate::settings::Agent as Choice;
use cg_core::assistant::Order;
use cg_core::onboarding::{AgentStep, CatalogEntry, agent_step};
use cg_core::ports::ModelProvider;
use cg_providers::registry::CUSTOM;
use cg_ui::setup::{Agent, AgentKind, AgentStatus, SetupOrder};
use std::future::Future;
use std::sync::Arc;

const CHECKING: &str = "Checking the agents…";

#[derive(Default)]
pub(super) struct Connecting {
    checked: Vec<Checked>,
    pub(super) provider: Option<Arc<dyn ModelProvider>>,
    check: Job,
    pub(super) choice: Job,
    connection: Job,
}

pub(super) enum News {
    /// The numbers tell which check, choice or connection it belongs to.
    Checked(u64, Vec<Checked>),
    /// The provider, and why it cannot be used yet.
    Provider(u64, Option<Arc<dyn ModelProvider>>, Option<String>),
    Connected(u64, String, Result<(), String>),
    KeyRemoved(String, Result<(), String>),
}

impl From<News> for Message {
    fn from(news: News) -> Self {
        Self::Agents(news)
    }
}

impl Setup {
    pub(super) fn obey_agents(&mut self, order: SetupOrder) {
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
                    let _ = messages.send(News::KeyRemoved(id, removed).into());
                });
            }
            _ => unreachable!("`Setup::obey` sends only what is handled here"),
        }
    }

    pub(super) fn agents_news(&mut self, news: News) {
        match news {
            News::Checked(number, checked) if self.connecting.check.is_current(number) => self.agents_checked(checked),
            News::Provider(number, provider, problem) if self.connecting.choice.is_current(number) => {
                let before = std::mem::replace(&mut self.connecting.provider, provider);
                self.order(Order::UseProvider(self.connecting.provider.clone()));
                if problem.is_some() {
                    self.view.message = problem;
                }
                let provider = self.connecting.provider.clone();
                tokio::spawn(async move {
                    if let Some(before) = before {
                        before.shutdown().await;
                    }
                    if let Some(provider) = provider {
                        provider.warm_up().await;
                    }
                });
            }
            News::Connected(number, id, result) if self.connecting.connection.is_current(number) => {
                self.view.connecting = None;
                match result {
                    Ok(()) => self.connected(id),
                    Err(problem) => self.view.message = Some(problem),
                }
            }
            News::KeyRemoved(id, Ok(())) => {
                self.view.message = Some(format!("Removed the {} key from the {}.", self.name(&id), cg_core::system::KEYRING));
                if let Some(choice) = self.choice().filter(|choice| choice.id == id) {
                    self.order(Order::Stop);
                    self.use_agent(choice);
                }
                self.check();
            }
            News::KeyRemoved(_, Err(problem)) => self.view.message = Some(problem),
            // Replaced or cancelled.
            News::Checked(..) | News::Provider(..) | News::Connected(..) => {}
        }
    }

    fn choice(&self) -> Option<Choice> {
        self.parts.settings.get().agent
    }

    fn name(&self, id: &str) -> String {
        self.view.agents.iter().find(|agent| agent.id == id).map_or_else(|| id.to_owned(), |agent| agent.name.clone())
    }

    pub(super) fn list_agents(&mut self) {
        let choice = self.choice();
        let agents = self.parts.agents.list().into_iter().map(|listed| {
            let checked = self.connecting.checked.iter().find(|checked| checked.health.provider_id == listed.provider_id);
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

    pub(super) fn check(&mut self) {
        let (agents, messages) = (self.parts.agents.clone(), self.messages.clone());
        self.connecting.check.start(|number| async move {
            let _ = messages.send(News::Checked(number, agents.check().await).into());
        });
    }

    fn agents_checked(&mut self, checked: Vec<Checked>) {
        self.connecting.checked = checked;
        self.list_agents();
        if self.view.message.as_deref() == Some(CHECKING) {
            self.view.message = None;
        }
        let unclear = self.connecting.checked.iter().find(|checked| checked.status == AgentStatus::Unclear);
        if let Some(checked) = unclear.filter(|_| self.view.message.is_none()) {
            let name = self.name(&checked.health.provider_id);
            self.view.message = Some(format!("{name} could not be checked: {}", checked.health.reason));
        }
        let catalog = self.view.agents.iter().filter(|agent| agent.kind == AgentKind::Subscription);
        let entry =
            |agent: &Agent| CatalogEntry { id: agent.id.clone(), title: agent.name.clone(), models: agent.models.clone() };
        let healths: Vec<_> = self.connecting.checked.iter().map(|checked| checked.health.clone()).collect();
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

    pub(super) fn use_agent(&mut self, choice: Choice) {
        self.parts.settings.change(|settings| settings.agent = Some(choice.clone()));
        let (agents, messages) = (self.parts.agents.clone(), self.messages.clone());
        self.connecting.choice.start(|number| async move {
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
            let _ = messages.send(News::Provider(number, provider, problem).into());
        });
    }

    /// Runs one attempt to connect an agent. It replaces an earlier one.
    fn connect(&mut self, id: &str, message: String, work: impl Future<Output = Result<(), String>> + Send + 'static) {
        self.view.connecting = Some(id.to_owned());
        self.view.message = Some(message);
        let (id, messages) = (id.to_owned(), self.messages.clone());
        self.connecting.connection.start(|number| async move {
            let result = work.await;
            let _ = messages.send(News::Connected(number, id, result).into());
        });
    }

    fn cancel_connecting(&mut self) {
        self.connecting.connection.stop();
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
        let saved = self.connecting.checked.iter_mut().find(|checked| kind == AgentKind::Key && checked.health.provider_id == id);
        if let Some(saved) = saved {
            saved.status = AgentStatus::Ready;
        }
        self.use_agent(Choice { id, model });
        self.list_agents();
        self.check();
    }
}
