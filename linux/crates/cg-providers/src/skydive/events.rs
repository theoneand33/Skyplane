//! What the service says on the data channel, and how the answers to it are written.

use serde_json::{Value, json};
use uuid::Uuid;

#[derive(Debug)]
pub enum Event {
    Created {
        session: String,
    },
    Commands(Vec<Update>),
    Label(String),
    SafetyStarted,
    SafetyFinished {
        is_allowed: bool,
        why: String,
    },
    ToolCall(String),
    /// Its code, such as `rate_limit_exceeded`.
    Error(String),
    /// The session is over, or the connection is.
    Closed,
}

#[derive(Debug)]
pub enum Update {
    /// A command is still being written.
    Writing,
    Ready {
        id: String,
        command: Value,
    },
}

impl Event {
    /// `None` for what Skyplane has no use for.
    pub fn parse(text: &str) -> Option<Self> {
        let event: Value = serde_json::from_str(text).ok()?;
        let string = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        Some(match event["type"].as_str()? {
            "session.created" => Self::Created { session: string(&event["session"]["id"]) },
            "computer.commands" => Self::Commands(event["updates"].as_array()?.iter().filter_map(update).collect()),
            "computer.label.updated" => {
                let label = [&event["label"], &event["label"]["text"], &event["title"], &event["text"]];
                Self::Label(label.iter().find_map(|label| label.as_str())?.to_owned())
            }
            "computer.safety.started" => Self::SafetyStarted,
            "computer.safety.finished" => {
                Self::SafetyFinished { is_allowed: event["outcome"] == "allowed", why: string(&event["explanation"]) }
            }
            "tool.call" => Self::ToolCall(string(&event["call_id"])),
            "error" => {
                let code = event["error"]["code"].as_str().or(event["code"].as_str()).unwrap_or("unknown");
                Self::Error(code.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(60).collect())
            }
            "session.closed" | "closed" => Self::Closed,
            _ => return None,
        })
    }
}

fn update(update: &Value) -> Option<Update> {
    match update["op"].as_str()? {
        "begin" | "delta" => Some(Update::Writing),
        "ready" => Some(Update::Ready { id: update["command_id"].as_str()?.to_owned(), command: update["command"].clone() }),
        _ => None,
    }
}

/// What became of a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Done,
    /// It was tried and did not work.
    Failed,
    /// Skyplane has no such command, or not like this.
    Unknown,
    /// The screen was no longer the one it was meant for.
    Skipped,
}

/// `micros` is the time since the session began, on a clock that never goes back.
pub fn result(id: &str, answer: Answer, micros: u64) -> Value {
    match answer {
        Answer::Done => json!({"command_id": id, "status": "succeeded", "timestamp": micros}),
        Answer::Failed => json!({"command_id": id, "status": "failed", "code": "execution_failed"}),
        Answer::Unknown => json!({"command_id": id, "status": "failed", "code": "invalid_command"}),
        Answer::Skipped => json!({"command_id": id, "status": "skipped", "code": "stale_context"}),
    }
}

pub fn results(results: Vec<Value>, held: &[String]) -> Value {
    event("computer.command.results", json!({"results": results, "held_modifiers": held}))
}

pub fn instruction(text: &str) -> Value {
    event("input.text.append", json!({"source": "typed", "text": text, "submission_id": Uuid::new_v4().to_string()}))
}

/// Skyplane offers no tools.
pub fn no_such_tool(call: &str) -> Value {
    event("tool.result.submit", json!({"call_id": call, "status": "failed", "output": "There is no such tool."}))
}

pub fn close() -> Value {
    event("session.close", json!({}))
}

fn event(kind: &str, mut body: Value) -> Value {
    body["type"] = kind.into();
    body["event_id"] = Uuid::new_v4().to_string().into();
    body
}
