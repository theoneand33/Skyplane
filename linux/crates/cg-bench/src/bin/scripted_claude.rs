//! Takes the place of `claude -p`: the same messages, with fixed delays and a scripted answer.

use cg_bench::delays::{FIRST_TOKEN, FIRST_TOKEN_SEEING, MODEL_START, TOKEN, TOKEN_CHARS};
use cg_bench::script::{WARM, answer};
use serde_json::{Value, json};
use std::io::{BufRead, Write, stdin, stdout};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).is_none_or(|arg| arg != "-p") {
        println!("{}", json!({"loggedIn": true, "subscriptionType": "scripted"}));
        return;
    }
    let instructions = args.iter().position(|arg| arg == "--system-prompt").and_then(|at| args.get(at + 1)).cloned();
    let instructions = instructions.unwrap_or_default();
    let ready_at = Instant::now() + MODEL_START;
    let (sender, messages) = channel();
    std::thread::spawn(move || {
        for line in stdin().lock().lines().map_while(Result::ok) {
            if serde_json::from_str::<Value>(&line).is_ok_and(|message| sender.send(message).is_err()) {
                return;
            }
        }
    });
    while let Ok(message) = messages.recv() {
        match message["type"].as_str() {
            Some("user") => tell(&message, &instructions, ready_at, &messages),
            Some("control_request") => confirm(&message),
            _ => {}
        }
    }
}

fn tell(message: &Value, instructions: &str, ready_at: Instant, messages: &Receiver<Value>) {
    let content = &message["message"]["content"];
    let first_token = if content[1].is_null() { FIRST_TOKEN } else { FIRST_TOKEN_SEEING };
    let text = content[0]["text"].as_str().unwrap_or_default();
    let instruction = text.strip_prefix("User instruction: ").and_then(|rest| rest.lines().next()).unwrap_or_default();
    let is_warm = instruction == WARM;
    let answer = answer(instruction, text, instructions);
    let mut wait = if is_warm { Duration::ZERO } else { ready_at.saturating_duration_since(Instant::now()) + first_token };
    let characters: Vec<char> = answer.chars().collect();
    for token in characters.chunks(TOKEN_CHARS) {
        match messages.recv_timeout(wait) {
            Ok(request) if request["type"] == "control_request" => {
                confirm(&request);
                send(&json!({"type": "result", "subtype": "error_during_execution", "is_error": true}));
                return;
            }
            Err(RecvTimeoutError::Disconnected) => return,
            _ => {}
        }
        let text: String = token.iter().collect();
        let delta = json!({"type": "content_block_delta", "delta": {"type": "text_delta", "text": text}});
        send(&json!({"type": "stream_event", "event": delta}));
        wait = if is_warm { Duration::ZERO } else { TOKEN };
    }
    send(&json!({"type": "result", "is_error": false, "result": answer, "usage": {"input_tokens": 1, "output_tokens": 1}}));
}

/// Agrees to a request, such as to stop.
fn confirm(request: &Value) {
    let response = json!({"subtype": "success", "request_id": request["request_id"]});
    send(&json!({"type": "control_response", "response": response}));
}

fn send(message: &Value) {
    let mut out = stdout().lock();
    // The other side may have gone already.
    let _ = writeln!(out, "{message}").and_then(|()| out.flush());
}
