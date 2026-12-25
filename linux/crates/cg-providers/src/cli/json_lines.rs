//! A running tool that reads and writes one JSON message per line.

use super::process::{Program, Running, command};
use cg_core::ports::ProviderError;
use serde_json::Value;
use std::path::Path;
use std::process::Stdio;
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdin, ChildStdout};

#[derive(Debug)]
pub(super) struct JsonLines {
    process: Running,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    /// The line being read. It stays here so that a cancelled read loses nothing.
    line: Vec<u8>,
    /// Set while a message is only partly written. If that is cancelled the tool cannot be used on.
    writing: bool,
    /// The tool's working folder: empty and private, so it finds no project files to read.
    folder: TempDir,
}

impl JsonLines {
    /// Starts it with these arguments, and with `settings` added to its environment.
    pub(super) fn start(program: &Program, args: &[String], settings: &[(&str, &str)]) -> Result<Self, ProviderError> {
        let program = program.find()?;
        let folder = tempfile::Builder::new()
            .prefix("skyplane-desktop-")
            .tempdir()
            .map_err(|error| ProviderError::Other(format!("Could not create a temporary folder: {error}")))?;
        let mut command = command(&program, args);
        command.envs(settings.iter().copied());
        command.current_dir(folder.path()).stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut process = Running::start(command)?;
        let child = process.child();
        let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(ProviderError::Other("The command has no input or output".into()));
        };
        Ok(Self { process, input, output: BufReader::new(output), line: Vec::new(), writing: false, folder })
    }

    pub(super) fn folder(&self) -> &Path {
        self.folder.path()
    }

    pub(super) fn is_usable(&mut self) -> bool {
        !self.writing && !self.process.has_exited()
    }

    pub(super) async fn send(&mut self, message: &Value) -> Result<(), ProviderError> {
        let mut line = message.to_string();
        line.push('\n');
        self.writing = true;
        self.input.write_all(line.as_bytes()).await.map_err(|_| disconnected())?;
        self.input.flush().await.map_err(|_| disconnected())?;
        self.writing = false;
        Ok(())
    }

    /// The next message. Lines that are not JSON, such as log output, are skipped.
    pub(super) async fn receive(&mut self) -> Result<Value, ProviderError> {
        loop {
            let read = self.output.read_until(b'\n', &mut self.line).await;
            if self.line.is_empty() || read.is_err() {
                return Err(disconnected());
            }
            let message = serde_json::from_slice(&self.line);
            self.line.clear();
            if let Ok(message) = message {
                return Ok(message);
            }
        }
    }
}

fn disconnected() -> ProviderError {
    ProviderError::Other("The command stopped unexpectedly".into())
}
