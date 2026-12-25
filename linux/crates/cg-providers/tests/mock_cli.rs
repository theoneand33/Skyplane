//! Acts as `claude`, `codex` or an ACP agent, depending on its arguments.
//!
//! Tests link to it from a folder of their own. `scenario.json` in that folder changes what it does,
//! and `log.jsonl` receives its arguments and every message it gets.

use serde_json::{Value, json};
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, Write, stdin, stdout};
use std::path::Path;
use std::time::{Duration, Instant};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let folder = Path::new(&args[0]).parent().expect("started by path");
    let scenario = fs::read(folder.join("scenario.json")).ok().and_then(|text| serde_json::from_slice(&text).ok());
    let log = OpenOptions::new().append(true).create(true).open(folder.join("log.jsonl")).expect("a writable folder");
    let mut mock = Mock { scenario: scenario.unwrap_or_default(), log, turn: 0, open: None };
    mock.note(&json!({"args": args[1..], "cwd": std::env::current_dir().unwrap(),
        "readsNotes": std::env::var_os("CLAUDE_CODE_DISABLE_CLAUDE_MDS").is_none()}));
    match args[1].as_str() {
        "-p" => mock.serve(Mock::claude),
        "app-server" => mock.serve(Mock::codex),
        "acp" => mock.serve(Mock::acp),
        "browser" => mock.browse(folder),
        _ => {
            #[allow(clippy::zombie_processes, reason = "the browser outlives the sign-in")]
            if mock.has("opens_browser") {
                std::process::Command::new(&args[0]).arg("browser").spawn().unwrap();
            }
            print!("{}", mock.scenario["prints"].as_str().unwrap_or_default());
            std::process::exit(mock.scenario["exits"].as_i64().unwrap_or(0) as i32);
        }
    }
}

struct Mock {
    scenario: Value,
    log: File,
    turn: u64,
    /// The question that was cancelled, or left unanswered until it is.
    open: Option<Value>,
}

impl Mock {
    fn note(&mut self, entry: &Value) {
        // One write, so that lines of two processes never mix.
        self.log.write_all(format!("{entry}\n").as_bytes()).unwrap();
    }

    fn serve(&mut self, answer: fn(&mut Self, &Value)) {
        println!("a line that is not JSON");
        for line in stdin().lock().lines() {
            let message: Value = serde_json::from_str(&line.unwrap()).unwrap();
            self.note(&message);
            answer(self, &message);
        }
    }

    /// Stays open until the test closes it.
    fn browse(&mut self, folder: &Path) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !folder.join("close").exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        self.note(&json!({"browser": "closed"}));
    }

    fn has(&self, name: &str) -> bool {
        self.scenario[name] == true
    }

    /// Counts a question. The scenario can make the command end or hang at a certain one.
    fn begin_turn(&mut self) -> Next {
        self.turn += 1;
        if self.scenario["dies_at"] == self.turn {
            std::process::exit(1);
        }
        if self.scenario["hangs_at"] == self.turn { Next::Hang } else { Next::Answer }
    }

    fn decision(&self) -> String {
        match self.scenario["says"].as_str() {
            Some(text) => text.into(),
            None => json!({
                "actions": [{"kind": "click", "x": 5, "y": 6, "reason": "Click"}],
                "statusLabel": "Clicking",
                "spokenReply": format!("Turn {}", self.turn),
                "done": true,
            })
            .to_string(),
        }
    }

    fn claude(&mut self, message: &Value) {
        if message["type"] == "control_request" {
            if !self.has("ignores_interrupts") {
                let response = json!({"subtype": "success", "request_id": message["request_id"]});
                send(&json!({"type": "control_response", "response": response}));
                send(&json!({"type": "result", "is_error": true, "subtype": "error_during_execution", "result": "stale"}));
            }
            return;
        }
        if matches!(self.begin_turn(), Next::Hang) {
            return;
        }
        let text = self.decision();
        for piece in halves(&text) {
            let delta = json!({"type": "content_block_delta", "delta": {"type": "text_delta", "text": piece}});
            send(&json!({"type": "stream_event", "event": delta}));
        }
        let usage = json!({"input_tokens": 300, "cache_read_input_tokens": 250, "output_tokens": 30});
        let failed = self.has("reports_error");
        let result = if failed { "Not signed in, token sk-secret-1".into() } else { text };
        send(&json!({"type": "result", "is_error": failed, "result": result, "usage": usage, "total_cost_usd": 0.01}));
    }

    fn codex(&mut self, message: &Value) {
        let id = &message["id"];
        match message["method"].as_str().unwrap_or_default() {
            "initialize" => reply(id, json!({"userAgent": "mock"})),
            "config/read" => reply(id, json!({"config": {"mcp_servers": {"files": {"command": "files-server"}}}})),
            "thread/start" => reply(id, json!({"thread": {"id": "thread-1"}})),
            "turn/interrupt" => {
                self.open = Some(id.clone());
                reply(id, json!({}));
            }
            "turn/start" => {
                let next = self.begin_turn();
                let turn = format!("turn-{}", self.turn);
                reply(id, json!({"turn": {"id": turn}}));
                if matches!(next, Next::Hang) {
                    let begin = "{\"statusLabel\": \"Started\",";
                    return notice("item/agentMessage/delta", json!({"turnId": turn, "delta": begin}));
                }
                if self.open.take().is_some() {
                    // What was still on its way when the last turn was interrupted.
                    notice("item/agentMessage/delta", json!({"turnId": "turn-1", "delta": "{\"spokenReply\": \"stale\"}"}));
                    notice("turn/completed", json!({"turn": {"id": "turn-1", "status": "interrupted"}}));
                }
                self.codex_turn(&turn);
            }
            _ => {}
        }
    }

    fn codex_turn(&mut self, turn: &str) {
        if self.has("asks_approval") {
            send(&json!({"id": "a", "method": "item/commandExecution/requestApproval", "params": {}}));
        }
        if let Some(tool) = self.scenario["uses_tool"].as_str() {
            notice("item/started", json!({"turnId": turn, "item": {"type": tool}}));
        }
        if self.has("reconnects") {
            notice("error", json!({"turnId": turn, "willRetry": true, "error": {"message": "Reconnecting"}}));
        }
        if self.has("reports_error") {
            let error = json!({"message": "The usage limit was reached"});
            return notice("turn/completed", json!({"turn": {"id": turn, "status": "failed", "error": error}}));
        }
        let text = self.decision();
        notice("item/started", json!({"turnId": turn, "item": {"type": "reasoning"}}));
        for piece in halves(&text) {
            notice("item/agentMessage/delta", json!({"turnId": turn, "delta": piece}));
        }
        notice("item/completed", json!({"turnId": turn, "item": {"type": "agentMessage", "text": text}}));
        let last = json!({"inputTokens": 500, "cachedInputTokens": 400, "outputTokens": 40});
        notice("thread/tokenUsage/updated", json!({"turnId": turn, "tokenUsage": {"last": last}}));
        notice("turn/completed", json!({"turn": {"id": turn, "status": "completed"}}));
    }

    fn acp(&mut self, message: &Value) {
        let id = &message["id"];
        match message["method"].as_str().unwrap_or_default() {
            "initialize" => {
                let image = !self.has("blind");
                reply(id, json!({"protocolVersion": 1, "agentCapabilities": {"promptCapabilities": {"image": image}}}));
            }
            "session/new" => {
                let options: Vec<_> = if self.has("no_options") { vec![] } else { vec!["mode", "model"] };
                let options: Vec<_> = options.into_iter().map(|id| json!({"id": id, "type": "select"})).collect();
                reply(id, json!({"sessionId": "session-1", "configOptions": options}));
            }
            "authenticate" | "session/set_config_option" => reply(id, json!({})),
            "session/set_model" => send(&json!({"id": id, "error": {"code": -32601, "message": "Unknown method"}})),
            "session/prompt" => {
                if matches!(self.begin_turn(), Next::Hang) {
                    self.open = Some(id.clone());
                    return;
                }
                send(&json!({"id": "p", "method": "session/request_permission", "params": {}}));
                send(&json!({"id": "f", "method": "fs/read_text_file", "params": {}}));
                update("agent_thought_chunk", "{\"spokenReply\": \"a thought\", \"actions\": [{\"kind\": \"click\"}]}");
                for piece in halves(&self.decision()) {
                    update("agent_message_chunk", piece);
                }
                let usage = json!({"inputTokens": 410, "cachedReadTokens": 180, "outputTokens": 24});
                reply(id, json!({"stopReason": "end_turn", "usage": usage}));
            }
            "session/cancel" => {
                if let Some(open) = self.open.take() {
                    update("agent_message_chunk", "{\"spokenReply\": \"stale\"}");
                    reply(&open, json!({"stopReason": "cancelled"}));
                }
            }
            _ => {}
        }
    }
}

enum Next {
    Answer,
    Hang,
}

fn halves(text: &str) -> [&str; 2] {
    let (first, second) = text.split_at(text.len() / 2);
    [first, second]
}

fn send(message: &Value) {
    let mut out = stdout().lock();
    // The other side may have gone already.
    let _ = writeln!(out, "{message}").and_then(|()| out.flush());
}

fn reply(id: &Value, result: Value) {
    send(&json!({"jsonrpc": "2.0", "id": id, "result": result}));
}

fn notice(method: &str, params: Value) {
    send(&json!({"jsonrpc": "2.0", "method": method, "params": params}));
}

fn update(kind: &str, text: &str) {
    notice("session/update", json!({"update": {"sessionUpdate": kind, "content": {"type": "text", "text": text}}}));
}
