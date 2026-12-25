//! Claude Code: `claude -p` with JSON lines in both directions.

use super::json_lines::JsonLines;
use super::process::run;
use super::{Agent, HEALTH_LIMIT, Program, Question, TextHandler, failed, tidy};
use crate::decision::{Answer, invalid};
use crate::prompt;
use async_trait::async_trait;
use base64::prelude::{BASE64_STANDARD, Engine};
use cg_core::capabilities::{AuthMode, ProviderCapabilities, ProviderHealth};
use cg_core::models::{TokenUsage, new_id};
use cg_core::ports::ProviderError;
use cg_core::trace::{self, Stage};
use serde_json::{Value, json};

pub const ID: &str = "claude-subscription";
const MODELS: [&str; 3] = ["sonnet", "haiku", "opus"];

/// The user's own CLAUDE.md is about writing programs. Every question would carry it along.
const SETTINGS: [(&str, &str); 1] = [("CLAUDE_CODE_DISABLE_CLAUDE_MDS", "1")];

pub struct Claude {
    program: Program,
    model: String,
}

pub struct Session(JsonLines);

impl Claude {
    pub fn new(program: Program, model: Option<&str>) -> Self {
        Self { program, model: model.unwrap_or(MODELS[0]).into() }
    }

    /// No tools, no MCP servers and no stored session: the model only decides.
    fn args(&self) -> Vec<String> {
        [
            "-p",
            "--verbose",
            "--include-partial-messages",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--tools",
            "",
            "--strict-mcp-config",
            "--effort",
            "low",
            "--no-session-persistence",
            "--disable-slash-commands",
            "--system-prompt",
            prompt::INSTRUCTIONS.as_str(),
            "--model",
            &self.model,
        ]
        .map(str::to_owned)
        .to_vec()
    }

    async fn sign_in(&self) -> Result<String, ProviderError> {
        let output = run(&self.program.find()?, &["auth", "status"].map(str::to_owned), HEALTH_LIMIT).await?;
        let status: Value = serde_json::from_str(&output.stdout).unwrap_or_default();
        match status["loggedIn"].as_bool() {
            Some(true) => {}
            Some(false) => return Err(ProviderError::UserFacing("Claude Code needs sign-in. Run claude auth login.".into())),
            None => return Err(failed(&output)),
        }
        let plan = status["planTier"].as_str().or(status["subscriptionType"].as_str());
        Ok(plan.map_or_else(|| "Signed in".into(), |plan| format!("Signed in ({plan})")))
    }
}

#[async_trait]
impl Agent for Claude {
    type Session = Session;

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            provider_id: ID.into(),
            display_name: "Claude Code (claude.ai subscription)".into(),
            auth_mode: AuthMode::SubscriptionCli,
            supports_images: true,
            supports_cancellation: true,
            default_model: self.model.clone(),
            available_models: MODELS.map(str::to_owned).to_vec(),
            takes_small_steps: false,
            notes: "Uses the claude command you are signed in to, without its tools.".into(),
        }
    }

    async fn health(&self) -> ProviderHealth {
        ProviderHealth::new(self.capabilities(), self.sign_in().await)
    }

    async fn start(&self) -> Result<Session, ProviderError> {
        Ok(Session(JsonLines::start(&self.program, &self.args(), &SETTINGS)?))
    }

    async fn renew(&self, _long: Session) -> Result<Session, ProviderError> {
        self.start().await
    }

    fn is_usable(&self, session: &mut Session) -> bool {
        session.0.is_usable()
    }

    async fn ask(&self, session: &mut Session, question: &Question, on_text: TextHandler<'_>) -> Result<Answer, ProviderError> {
        let mut content = vec![json!({"type": "text", "text": question.text})];
        if !question.jpeg.is_empty() {
            let data = BASE64_STANDARD.encode(&question.jpeg);
            content.push(json!({"type": "image", "source": {"type": "base64", "media_type": "image/jpeg", "data": data}}));
        }
        session.0.send(&json!({"type": "user", "message": {"role": "user", "content": content}})).await?;
        trace::mark(Stage::RequestSent);
        loop {
            let message = session.0.receive().await?;
            if message["type"] == "stream_event" {
                let delta = &message["event"]["delta"];
                if let ("text_delta", Some(text)) = (delta["type"].as_str().unwrap_or_default(), delta["text"].as_str()) {
                    on_text(text);
                }
            } else if message["type"] == "result" {
                return result(&message);
            }
        }
    }

    /// The process stays, since a new one takes seconds to give its first answer.
    async fn interrupt(&self, session: &mut Session) -> bool {
        if !session.0.is_usable() {
            return false;
        }
        let stop = json!({"type": "control_request", "request_id": new_id(), "request": {"subtype": "interrupt"}});
        if session.0.send(&stop).await.is_err() {
            return false;
        }
        // The stopped question still gets a result, which must not be taken for the next one's.
        loop {
            match session.0.receive().await {
                Ok(message) if message["type"] == "result" => return true,
                Ok(_) => {}
                Err(_) => return false,
            }
        }
    }
}

fn result(message: &Value) -> Result<Answer, ProviderError> {
    let text = message["result"].as_str().unwrap_or_default();
    if message["is_error"] == true {
        return Err(ProviderError::Other(tidy(if text.is_empty() { "Claude Code reported an error" } else { text })));
    }
    if text.is_empty() {
        return Err(invalid("Claude Code returned no text"));
    }
    let usage = &message["usage"];
    let count = |name: &str| usage[name].as_u64().unwrap_or(0);
    let usage = usage.is_object().then(|| TokenUsage {
        input_tokens: count("input_tokens"),
        cached_input_tokens: count("cache_read_input_tokens"),
        output_tokens: count("output_tokens"),
        estimated_cost_usd: message["total_cost_usd"].as_f64(),
    });
    Ok(Answer { text: text.into(), usage })
}
