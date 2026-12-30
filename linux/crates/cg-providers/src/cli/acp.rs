//! Any agent that speaks the Agent Client Protocol: OpenCode, Antigravity, Cursor, Devin and others.

use super::process::{Output, run};
use super::rpc::Rpc;
use super::{Agent, HEALTH_LIMIT, Program, Question, TextHandler, failed};
use crate::cli::Subscription;
use crate::decision::{Answer, invalid};
use crate::{VERSION, prompt};
use async_trait::async_trait;
use base64::prelude::{BASE64_STANDARD, Engine};
use cg_core::capabilities::{AuthMode, ProviderCapabilities, ProviderHealth};
use cg_core::models::TokenUsage;
use cg_core::ports::ProviderError;
use cg_core::trace::{self, Stage};
use serde_json::{Value, json};

pub const OPEN_CODE: &str = "acp-opencode";
pub const ANTIGRAVITY: &str = "acp-antigravity";
pub const CURSOR: &str = "acp-cursor";
pub const DEVIN: &str = "acp-devin";
/// The agent the user added.
pub const CUSTOM: &str = "acp-custom";

const OPEN_CODE_MODELS: [&str; 4] = [
    "opencode/nemotron-3.5-super-vl-free",
    "opencode/big-pickle",
    "opencode/deepseek-v4.1-flash-free",
    "opencode/mimo-v2.6-flash-free",
];
const ANTIGRAVITY_MODELS: [&str; 6] = [
    "gemini-4-neon-low",
    "gemini-4-neon-medium",
    "gemini-4-neon-high",
    "gemini-4-carbon-medium",
    "claude-sonnet-5-5-low",
    "claude-sonnet-5-5-medium",
];

/// The model name that leaves the choice to the agent.
const AGENTS_CHOICE: &str = "default";

const REMINDER: &str = "Respond with ONLY one raw JSON object matching the Skyplane schema (actions first, then annotations, \
                        statusLabel, spokenReply, taskTitle, memoryUpdates, needsVerification, done).";

/// What is known about one agent.
#[derive(Debug, Clone)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub program: Program,
    pub args: Vec<String>,
    /// The first one is the default.
    pub models: Vec<String>,
    /// A mode in which the agent plans and changes nothing.
    pub planning_mode: Option<&'static str>,
    pub sign_in_method: Option<&'static str>,
    pub check: Check,
}

/// How to find out whether the user is signed in.
#[derive(Debug, Clone, Copy)]
pub enum Check {
    /// There is no way to ask.
    Installed,
    /// The command lists the models the user has access to.
    Models,
    /// The command succeeds, and says none of `refusals`, only when signed in.
    SignIn { args: &'static [&'static str], refusals: &'static [&'static str], hint: &'static str },
}

impl Profile {
    /// One of the agents that Skyplane knows.
    pub fn of(id: &str) -> Option<Self> {
        let Subscription { id, name, command, .. } = *Subscription::find(id)?;
        let known = |models: &[&str], check| Self::new(id, name, command, models, check);
        Some(match id {
            OPEN_CODE => Self { planning_mode: Some("plan"), ..known(&OPEN_CODE_MODELS, Check::Models) },
            ANTIGRAVITY => {
                known(&ANTIGRAVITY_MODELS, Check::SignIn { args: &["login", "--status"], refusals: &[], hint: "agy login" })
            }
            CURSOR => {
                let refusals = &["unable to fetch user details", "not logged in", "authentication required"];
                let check = Check::SignIn { args: &["status"], refusals, hint: "cursor-agent login" };
                Self { sign_in_method: Some("cursor_login"), ..known(&[AGENTS_CHOICE, "auto", "sonnet-4.5", "gpt-5"], check) }
            }
            DEVIN => {
                let refusals = &["not logged in", "unauthenticated"];
                known(&[AGENTS_CHOICE], Check::SignIn { args: &["auth", "status"], refusals, hint: "devin auth login" })
            }
            _ => return None,
        })
    }

    fn new(id: &str, name: &str, command: &str, models: &[&str], check: Check) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            program: Program(command.into()),
            args: vec!["acp".into()],
            models: models.iter().map(|model| (*model).to_owned()).collect(),
            planning_mode: None,
            sign_in_method: None,
            check,
        }
    }

    /// An agent the user set up with a command line, such as `my-agent --acp`.
    pub fn custom(name: &str, command_line: &str) -> Option<Self> {
        let mut words = command_line.split_whitespace().map(str::to_owned);
        let program = words.next()?;
        let name = if name.trim().is_empty() { "ACP agent" } else { name.trim() };
        Some(Self { args: words.collect(), ..Self::new(CUSTOM, name, &program, &[AGENTS_CHOICE], Check::Installed) })
    }
}

pub struct Acp {
    profile: Profile,
    model: String,
}

pub struct Session {
    rpc: Rpc,
    id: String,
    takes_images: bool,
    /// The standing instructions were given in this conversation.
    instructed: bool,
}

impl Acp {
    pub fn new(mut profile: Profile, model: Option<&str>) -> Self {
        let model = model.map(str::to_owned).or_else(|| profile.models.first().cloned()).unwrap_or_else(|| AGENTS_CHOICE.into());
        if !profile.models.contains(&model) {
            profile.models.insert(0, model.clone());
        }
        Self { profile, model }
    }

    /// Starts an empty conversation in planning mode with the chosen model.
    async fn new_session(&self, rpc: &mut Rpc) -> Result<String, ProviderError> {
        let reply = rpc.call("session/new", json!({"cwd": rpc.folder(), "mcpServers": []}), &mut |_, _| {}).await?;
        let id = reply["sessionId"].as_str().filter(|id| !id.is_empty());
        let id = id.ok_or_else(|| invalid("the agent started no session"))?.to_owned();
        let options = reply["configOptions"].as_array();
        let has = |name: &str| options.is_some_and(|options| options.iter().any(|option| option["id"] == name));
        let set =
            |name: &str, value: &str| ("session/set_config_option", json!({"sessionId": id, "configId": name, "value": value}));
        let mut settings = Vec::new();
        if let Some(mode) = self.profile.planning_mode
            && has("mode")
        {
            settings.push(set("mode", mode));
        }
        if self.model != AGENTS_CHOICE {
            settings.push(if has("model") {
                set("model", &self.model)
            } else {
                ("session/set_model", json!({"sessionId": id, "modelId": self.model}))
            });
        }
        for (method, params) in settings {
            // An agent without this setting still works with its own choice.
            let _ = rpc.call(method, params, &mut |_, _| {}).await;
        }
        Ok(id)
    }

    /// Whether the user can use the agent, and the models it offers if it says so.
    async fn state(&self) -> Result<(String, Option<Vec<String>>), ProviderError> {
        let program = self.profile.program.find()?;
        let name = &self.profile.name;
        let ask = async |args: &[&str]| {
            let args: Vec<_> = args.iter().map(|arg| (*arg).to_owned()).collect();
            run(&program, &args, HEALTH_LIMIT).await
        };
        match self.profile.check {
            Check::Installed => Ok(("Installed".into(), None)),
            Check::Models => {
                let output = ask(&["models"]).await?;
                let models = listed_models(&output);
                if models.is_empty() && !output.ok {
                    return Err(failed(&output));
                }
                if models.is_empty() {
                    return Err(ProviderError::UserFacing(format!("{name} offers no models. Run opencode auth login.")));
                }
                Ok((format!("Ready, {} models", models.len()), Some(models)))
            }
            Check::SignIn { args, refusals, hint } => {
                let output = ask(args).await?;
                let text = format!("{} {}", output.stdout, output.stderr).to_lowercase();
                if output.ok && !refusals.iter().any(|refusal| text.contains(refusal)) {
                    Ok(("Signed in".into(), None))
                } else {
                    Err(ProviderError::UserFacing(format!("{name} needs sign-in. Run {hint}.")))
                }
            }
        }
    }
}

#[async_trait]
impl Agent for Acp {
    type Session = Session;

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            default_model: self.model.clone(),
            available_models: self.profile.models.clone(),
            ..ProviderCapabilities::new(self.profile.id.clone(), self.profile.name.clone(), AuthMode::SubscriptionCli)
        }
    }

    async fn health(&self) -> ProviderHealth {
        let mut capabilities = self.capabilities();
        let state = self.state().await.map(|(reason, models)| {
            if let Some(models) = models {
                if !models.contains(&capabilities.default_model) {
                    capabilities.default_model.clone_from(&models[0]);
                }
                capabilities.available_models = models;
            }
            reason
        });
        ProviderHealth::new(capabilities, state)
    }

    async fn start(&self) -> Result<Session, ProviderError> {
        // The agent asks before it uses a tool. A planner never needs one.
        let refuse =
            |method: &str| (method == "session/request_permission").then(|| json!({"outcome": {"outcome": "cancelled"}}));
        let mut rpc = Rpc::start(&self.profile.program, &self.profile.args, refuse)?;
        let hello = json!({
            "protocolVersion": 1,
            "clientCapabilities": {"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false},
            "clientInfo": {"name": "skyplane-desktop", "version": VERSION},
        });
        let agent = rpc.call("initialize", hello, &mut |_, _| {}).await?;
        let takes_images = agent["agentCapabilities"]["promptCapabilities"]["image"] != false;
        if let Some(method) = self.profile.sign_in_method {
            rpc.call("authenticate", json!({"methodId": method}), &mut |_, _| {}).await?;
        }
        let id = self.new_session(&mut rpc).await?;
        Ok(Session { rpc, id, takes_images, instructed: false })
    }

    async fn renew(&self, mut session: Session) -> Result<Session, ProviderError> {
        session.id = self.new_session(&mut session.rpc).await?;
        session.instructed = false;
        Ok(session)
    }

    fn is_usable(&self, session: &mut Session) -> bool {
        session.rpc.is_usable()
    }

    async fn ask(&self, session: &mut Session, question: &Question, on_text: TextHandler<'_>) -> Result<Answer, ProviderError> {
        let lead = if session.instructed { REMINDER } else { prompt::INSTRUCTIONS.as_str() };
        let mut content = vec![json!({"type": "text", "text": format!("{lead}\n\n{}", question.text)})];
        if session.takes_images && !question.jpeg.is_empty() {
            content.push(json!({"type": "image", "mimeType": "image/jpeg", "data": BASE64_STANDARD.encode(&question.jpeg)}));
        }
        let mut text = String::new();
        let mut listen = |method: &str, params: &Value| {
            if method == "session/update"
                && let Some(piece) = message_text(&params["update"])
            {
                text.push_str(piece);
                on_text(piece);
            }
        };
        trace::mark(Stage::RequestSent);
        let reply = session.rpc.call("session/prompt", json!({"sessionId": session.id, "prompt": content}), &mut listen).await?;
        session.instructed = true;
        Ok(Answer { text, usage: usage(&reply["usage"]) })
    }

    async fn interrupt(&self, session: &mut Session) -> bool {
        session.rpc.is_usable() && session.rpc.notify("session/cancel", json!({"sessionId": session.id})).await.is_ok()
    }
}

/// The text of an update that is part of the answer. The agent's thoughts and plans are not: they
/// may contain JSON that must never be taken for a decision.
fn message_text(update: &Value) -> Option<&str> {
    match update["sessionUpdate"].as_str() {
        None | Some("agent_message_chunk" | "agent_message") => update["content"]["text"].as_str().or(update["text"].as_str()),
        Some(_) => None,
    }
}

fn usage(usage: &Value) -> Option<TokenUsage> {
    let count = |names: [&str; 2]| names.iter().find_map(|name| usage[name].as_u64()).unwrap_or(0);
    let usage = TokenUsage {
        input_tokens: count(["inputTokens", "input_tokens"]),
        cached_input_tokens: count(["cachedReadTokens", "cached_input_tokens"]),
        written_input_tokens: 0,
        output_tokens: count(["outputTokens", "output_tokens"]),
        estimated_cost_usd: None,
    };
    (usage.input_tokens + usage.output_tokens > 0).then_some(usage)
}

/// The `provider/model` lines of a listing. Connected subscriptions and models that can see come first.
fn listed_models(output: &Output) -> Vec<String> {
    if !output.ok {
        return Vec::new();
    }
    let is_model = |line: &&str| line.contains('/') && !line.contains(char::is_whitespace);
    let mut models: Vec<String> = output.stdout.lines().map(str::trim).filter(is_model).map(str::to_owned).collect();
    let sees = |model: &str| ["-vl", "vision", "claude", "gpt-", "gemini"].iter().any(|name| model.contains(name));
    models.sort_by_cached_key(|model| (model.starts_with("opencode/"), !sees(&model.to_lowercase()), model.clone()));
    models.dedup();
    models
}
