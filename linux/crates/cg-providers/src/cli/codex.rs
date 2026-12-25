//! Codex with a ChatGPT subscription: `codex app-server`, JSON-RPC over standard input and output.

use super::process::run;
use super::rpc::Rpc;
use super::{Agent, HEALTH_LIMIT, Program, Question, TextHandler, failed, tidy};
use crate::decision::{Answer, invalid, says_done};
use crate::{VERSION, prompt};
use async_trait::async_trait;
use cg_core::capabilities::{AuthMode, ProviderCapabilities, ProviderHealth};
use cg_core::models::{ModelDecision, TokenUsage, TurnContext};
use cg_core::ports::ProviderError;
use cg_core::trace::{self, Stage};
use serde_json::{Value, json};
use std::io::Write;

pub const ID: &str = "codex-subscription";
const MODELS: [&str; 5] = ["gpt-6.2-sol", "gpt-6.3-astra", "gpt-6-luna", "gpt-6.1-sol", "gpt-5.6-sol"];
const EFFORT: &str = "low";

/// Features that are switched off, so that Codex only answers. This also makes prompts much shorter.
const UNUSED: [&str; 22] = [
    "shell_tool",
    "unified_exec",
    "multi_agent",
    "apps",
    "browser_use",
    "computer_use",
    "goals",
    "image_generation",
    "in_app_browser",
    "in_app_chat",
    "in_app_dictation",
    "in_app_local_automation",
    "in_app_voice",
    "model_catalog_in_context",
    "pets",
    "plugins",
    "remote_plugin",
    "sleep_tool",
    "view_image",
    "hooks",
    "code_mode_host",
    "tool_suggest",
];

pub struct Codex {
    program: Program,
    model: String,
}

pub struct Session {
    rpc: Rpc,
    thread: String,
    /// The running turn, once Codex has given it an id.
    turn: Option<String>,
    /// The last turn that was interrupted. Codex may still send notices for it.
    interrupted: Option<String>,
}

impl Codex {
    pub fn new(program: Program, model: Option<&str>) -> Self {
        Self { program, model: model.unwrap_or(MODELS[0]).into() }
    }

    /// The fastest tier the model offers.
    fn tier(&self) -> &'static str {
        if self.model == "gpt-6.2-sol" { "ultrafast" } else { "priority" }
    }

    async fn new_thread(&self, rpc: &mut Rpc) -> Result<String, ProviderError> {
        let folder = json!({"cwd": rpc.folder()});
        let user = rpc.call("config/read", folder, &mut |_, _| {}).await?;
        let params = json!({
            "model": self.model,
            "sandbox": "read-only",
            "approvalPolicy": "never",
            "ephemeral": true,
            "baseInstructions": *prompt::INSTRUCTIONS,
            "developerInstructions": "",
            "serviceTier": self.tier(),
            "cwd": rpc.folder(),
            "config": lean(&user["config"]),
        });
        let reply = rpc.call("thread/start", params, &mut |_, _| {}).await?;
        reply["thread"]["id"].as_str().map(str::to_owned).ok_or_else(|| invalid("Codex started no thread"))
    }

    async fn sign_in(&self) -> Result<String, ProviderError> {
        let status = run(&self.program.find()?, &["login", "status"].map(str::to_owned), HEALTH_LIMIT).await?;
        let text = format!("{} {}", status.stdout, status.stderr).to_lowercase();
        if text.contains("not logged in") {
            Err(ProviderError::UserFacing("Codex needs sign-in. Run codex login.".into()))
        } else if status.ok && text.contains("logged in") {
            Ok("Signed in".into())
        } else {
            Err(failed(&status))
        }
    }
}

#[async_trait]
impl Agent for Codex {
    type Session = Session;

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            provider_id: ID.into(),
            display_name: "Codex (ChatGPT subscription)".into(),
            auth_mode: AuthMode::SubscriptionCli,
            supports_images: true,
            supports_cancellation: true,
            default_model: self.model.clone(),
            available_models: MODELS.map(str::to_owned).to_vec(),
            takes_small_steps: false,
            notes: "Uses the codex command you are signed in to, read-only and without its tools.".into(),
        }
    }

    async fn health(&self) -> ProviderHealth {
        ProviderHealth::new(self.capabilities(), self.sign_in().await)
    }

    async fn start(&self) -> Result<Session, ProviderError> {
        // Codex asks before it runs or changes something. A planner never does either.
        let decline = |method: &str| method.to_lowercase().contains("approval").then(|| json!({"decision": "decline"}));
        let mut rpc = Rpc::start(&self.program, &["app-server".to_owned()], decline)?;
        rpc.call("initialize", json!({"clientInfo": {"name": "skyplane-desktop", "version": VERSION}}), &mut |_, _| {}).await?;
        rpc.notify("initialized", json!({})).await?;
        let thread = self.new_thread(&mut rpc).await?;
        Ok(Session { rpc, thread, turn: None, interrupted: None })
    }

    async fn renew(&self, mut session: Session) -> Result<Session, ProviderError> {
        session.thread = self.new_thread(&mut session.rpc).await?;
        Ok(session)
    }

    fn is_usable(&self, session: &mut Session) -> bool {
        session.rpc.is_usable()
    }

    async fn ask(&self, session: &mut Session, question: &Question, on_text: TextHandler<'_>) -> Result<Answer, ProviderError> {
        let mut input = vec![json!({"type": "text", "text": question.text})];
        // Codex takes pictures as files. This one is private and gone when the question ends.
        let mut picture = None;
        if !question.jpeg.is_empty() {
            let file = write_picture(session.rpc.folder(), &question.jpeg)
                .map_err(|error| ProviderError::Other(format!("Could not store the screenshot: {error}")))?;
            input.push(json!({"type": "localImage", "path": file.path()}));
            picture = Some(file);
        }
        let params = json!({"threadId": session.thread, "effort": EFFORT, "serviceTier": self.tier(), "input": input});
        let mut progress = Progress { ignored: session.interrupted.take(), ..Progress::default() };
        session.turn = None;
        trace::mark(Stage::RequestSent);
        let started =
            session.rpc.call("turn/start", params, &mut |method, params| progress.follow(method, params, on_text)).await?;
        let turn = started["turn"]["id"].as_str().map(str::to_owned);
        session.turn.clone_from(&turn);
        while !progress.ended {
            session.rpc.notice(&mut |method, params| progress.follow(method, params, on_text)).await?;
        }
        session.turn = None;
        drop(picture);
        progress.answer()
    }

    async fn interrupt(&self, session: &mut Session) -> bool {
        let Some(turn) = session.turn.take() else { return false };
        let params = json!({"threadId": session.thread, "turnId": turn});
        session.interrupted = Some(turn);
        session.rpc.send_request("turn/interrupt", params).await.is_ok()
    }

    /// Codex sometimes ends a turn without an answer. Only after a step that did something can
    /// "done" with nothing else mean that the step worked.
    fn check(&self, text: &str, decision: &ModelDecision, context: &TurnContext) -> Result<(), ProviderError> {
        let says_something = decision.is_cut
            || !decision.actions.is_empty()
            || !decision.annotations.is_empty()
            || !decision.spoken_reply.trim().is_empty()
            || !decision.memory_updates.is_empty();
        let confirms_a_step = context.step_index > 0 && !context.previous_outcomes.is_empty() && says_done(text);
        if says_something || confirms_a_step { Ok(()) } else { Err(invalid("Codex returned an empty decision")) }
    }
}

/// The settings of a thread that only answers. They go with the thread because Codex refuses to
/// start when a command line flag names a setting that its version does not have.
fn lean(user: &Value) -> Value {
    let mut config = json!({
        "notify": [],
        "project_doc_max_bytes": 0,
        "web_search": "disabled",
        "model_reasoning_effort": EFFORT,
        "agents.enabled": false,
        "skills.include_instructions": false,
    });
    for feature in UNUSED {
        config[format!("features.{feature}")] = json!(false);
    }
    // An empty list would be merged with the user's, so each server is switched off by its name.
    let servers = user["mcp_servers"].as_object().into_iter().flat_map(|servers| servers.keys());
    config["mcp_servers"] = servers.map(|name| (name.clone(), json!({"enabled": false}))).collect();
    config
}

fn write_picture(folder: &std::path::Path, jpeg: &[u8]) -> std::io::Result<tempfile::NamedTempFile> {
    let mut file = tempfile::Builder::new().prefix("frame-").suffix(".jpg").tempfile_in(folder)?;
    file.write_all(jpeg)?;
    file.flush()?;
    Ok(file)
}

/// What the notices of one turn have said so far.
#[derive(Debug, Default)]
struct Progress {
    ignored: Option<String>,
    text: String,
    usage: Option<TokenUsage>,
    /// Something Codex did instead of only answering.
    used_tool: Option<String>,
    error: Option<String>,
    ended: bool,
}

impl Progress {
    fn follow(&mut self, method: &str, params: &Value, on_text: TextHandler<'_>) {
        let turn = params["turnId"].as_str().or(params["turn"]["id"].as_str());
        if turn.is_some() && turn == self.ignored.as_deref() {
            return;
        }
        match method {
            "item/agentMessage/delta" => {
                let delta = params["delta"].as_str().unwrap_or_default();
                self.text.push_str(delta);
                on_text(delta);
            }
            "item/started" => {
                let kind = params["item"]["type"].as_str().unwrap_or("unknown");
                let harmless = ["userMessage", "hookPrompt", "agentMessage", "plan", "reasoning", "contextCompaction"];
                if !harmless.contains(&kind) {
                    self.used_tool = Some(kind.to_owned());
                }
            }
            "item/completed" => {
                let item = &params["item"];
                if let ("agentMessage", Some(text)) = (item["type"].as_str().unwrap_or_default(), item["text"].as_str())
                    && !text.is_empty()
                {
                    text.clone_into(&mut self.text);
                }
            }
            "thread/tokenUsage/updated" => {
                let last = &params["tokenUsage"]["last"];
                let count = |name: &str| last[name].as_u64().unwrap_or(0);
                self.usage = Some(TokenUsage {
                    input_tokens: count("inputTokens"),
                    cached_input_tokens: count("cachedInputTokens"),
                    output_tokens: count("outputTokens"),
                    estimated_cost_usd: None,
                });
            }
            "turn/completed" => {
                if params["turn"]["status"] == "failed" {
                    self.fail(&params["turn"]["error"]);
                }
                self.ended = true;
            }
            "error" if params["willRetry"] != true => {
                self.fail(&params["error"]);
                self.ended = true;
            }
            _ => {}
        }
    }

    fn fail(&mut self, error: &Value) {
        self.error = Some(tidy(error["message"].as_str().unwrap_or("Codex reported an error")));
    }

    fn answer(self) -> Result<Answer, ProviderError> {
        if let Some(tool) = self.used_tool {
            return Err(invalid(&format!("Codex tried to use a tool ({tool})")));
        }
        if let Some(error) = self.error {
            return Err(ProviderError::Other(error));
        }
        Ok(Answer { text: self.text, usage: self.usage })
    }
}
