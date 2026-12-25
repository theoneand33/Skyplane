//! JSON-RPC 2.0 over a tool's standard input and output.

use super::json_lines::JsonLines;
use super::process::Program;
use super::tidy;
use cg_core::ports::ProviderError;
use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;
use tokio::time::timeout;

/// How long a tool may take to confirm that it dropped a cancelled request.
const SETTLE: Duration = Duration::from_secs(3);

/// Receives the notices that arrive while a request runs: method and parameters.
pub(super) type NoticeHandler<'a> = &'a mut (dyn FnMut(&str, &Value) + Send);

#[derive(Debug)]
pub(super) struct Rpc {
    lines: JsonLines,
    next_id: u64,
    /// The request whose answer has not arrived. It outlives a cancelled call.
    open: Option<u64>,
    /// The answer to a request of the tool, `None` for one Skyplane does not know.
    answer: fn(&str) -> Option<Value>,
}

impl Rpc {
    pub(super) fn start(program: &Program, args: &[String], answer: fn(&str) -> Option<Value>) -> Result<Self, ProviderError> {
        Ok(Self { lines: JsonLines::start(program, args, &[])?, next_id: 1, open: None, answer })
    }

    pub(super) fn folder(&self) -> &Path {
        self.lines.folder()
    }

    pub(super) fn is_usable(&mut self) -> bool {
        self.lines.is_usable()
    }

    /// Sends a request and waits for its answer.
    pub(super) async fn call(
        &mut self,
        method: &str,
        params: Value,
        on_notice: NoticeHandler<'_>,
    ) -> Result<Value, ProviderError> {
        self.settle().await?;
        let id = self.send_request(method, params).await?;
        self.open = Some(id);
        self.answer_to(id, on_notice).await
    }

    /// Sends a request whose answer does not matter.
    pub(super) async fn send_request(&mut self, method: &str, params: Value) -> Result<u64, ProviderError> {
        let id = self.next_id;
        self.next_id += 1;
        self.lines.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})).await?;
        Ok(id)
    }

    pub(super) async fn notify(&mut self, method: &str, params: Value) -> Result<(), ProviderError> {
        self.lines.send(&json!({"jsonrpc": "2.0", "method": method, "params": params})).await
    }

    /// Waits for the next notice while no request is open.
    pub(super) async fn notice(&mut self, on_notice: NoticeHandler<'_>) -> Result<(), ProviderError> {
        let message = self.lines.receive().await?;
        self.handle(&message, on_notice).await
    }

    /// Lets a cancelled request end first, so that nothing it still says lands in the next one.
    async fn settle(&mut self) -> Result<(), ProviderError> {
        let Some(id) = self.open else { return Ok(()) };
        match timeout(SETTLE, self.answer_to(id, &mut |_, _| {})).await {
            // How the old request ended does not matter, only that it did.
            Ok(_) if self.open.is_none() => Ok(()),
            _ => Err(ProviderError::Other("The command did not stop its previous request".into())),
        }
    }

    async fn answer_to(&mut self, id: u64, on_notice: NoticeHandler<'_>) -> Result<Value, ProviderError> {
        loop {
            let mut message = self.lines.receive().await?;
            if message.get("method").is_some() {
                self.handle(&message, on_notice).await?;
            } else if message["id"] == id {
                self.open = None;
                let error = &message["error"];
                if error.is_null() {
                    return Ok(message["result"].take());
                }
                let text = error["data"]["message"].as_str().or(error["message"].as_str());
                return Err(ProviderError::Other(tidy(text.unwrap_or("The command reported an error"))));
            }
        }
    }

    async fn handle(&mut self, message: &Value, on_notice: NoticeHandler<'_>) -> Result<(), ProviderError> {
        let Some(method) = message["method"].as_str() else { return Ok(()) };
        let Some(id) = message.get("id") else {
            on_notice(method, &message["params"]);
            return Ok(());
        };
        let mut reply = json!({"jsonrpc": "2.0", "id": id});
        match (self.answer)(method) {
            Some(result) => reply["result"] = result,
            None => reply["error"] = json!({"code": -32601, "message": "Not supported by Skyplane"}),
        }
        self.lines.send(&reply).await
    }
}
