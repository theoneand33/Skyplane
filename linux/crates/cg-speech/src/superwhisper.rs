//! The user's own Superwhisper on Linux, through its command. It keeps every file it gets in its
//! history. On macOS its command only hands the file to the app, which may type the text itself.

use crate::recognizer::Recognizer;
use crate::wav;
use async_trait::async_trait;
use cg_core::ports::VoiceError;
use serde_json::Value;
use std::io::Write;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::process::Command;
use tokio::sync::Mutex;
use tokio::time::{Instant, sleep, timeout};
use tokio_util::sync::CancellationToken;

/// How long its command may take. It answers at once, except when it starts the service.
const COMMAND_LIMIT: Duration = Duration::from_secs(10);
/// How long a sentence waits while Superwhisper loads its models or is busy with a dictation.
const BUSY_LIMIT: Duration = Duration::from_secs(15);
const BUSY_PAUSE: Duration = Duration::from_millis(500);
const ANSWER_LIMIT: Duration = Duration::from_secs(60);
const ANSWER_PAUSE: Duration = Duration::from_millis(150);
/// Superwhisper gives the time in whole seconds.
const CLOCK_TOLERANCE: f64 = 2.0;

/// Where Superwhisper turns speech into text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// On the servers of its maker.
    Cloud,
    /// On this computer.
    Offline,
}

/// Cheap to clone. All clones share one queue, because Superwhisper takes one file at a time.
#[derive(Clone, Default)]
pub struct Superwhisper {
    /// `None` finds it anew each time, as the user may install or remove it.
    program: Option<PathBuf>,
    queue: Arc<Mutex<()>>,
}

fn failed(reason: impl std::fmt::Display) -> VoiceError {
    VoiceError(format!("Superwhisper: {reason}"))
}

fn installed() -> Option<PathBuf> {
    let own = std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/bin"));
    let path = std::env::var_os("PATH").unwrap_or_default();
    let folders = std::env::split_paths(&path).chain(own).chain([PathBuf::from("/opt/superwhisper/bin")]);
    folders.map(|folder| folder.join("superwhisper")).find(|program| program.is_file())
}

/// What went wrong, if the reply says so.
fn error(reply: &Value) -> Option<&str> {
    reply["error"].as_str().filter(|error| !error.is_empty())
}

impl Superwhisper {
    /// Uses this command.
    pub fn at(program: PathBuf) -> Self {
        Self { program: Some(program), ..Self::default() }
    }

    fn program(&self) -> Option<PathBuf> {
        self.program.clone().or_else(installed)
    }

    pub fn is_installed(&self) -> bool {
        self.program().is_some()
    }

    /// The mode it is in now. The user can change it in Superwhisper at any time.
    pub async fn mode(&self) -> Option<Mode> {
        match self.run(&["models", "show"]).await.ok()?["processing"].as_str()? {
            "cloud" => Some(Mode::Cloud),
            "offline" | "offline_lite" => Some(Mode::Offline),
            _ => None,
        }
    }

    async fn run(&self, arguments: &[&str]) -> Result<Value, VoiceError> {
        let program = self.program().ok_or_else(missing)?;
        let output = Command::new(program).args(arguments).stdin(Stdio::null()).kill_on_drop(true).output();
        let output = timeout(COMMAND_LIMIT, output).await.map_err(|_| failed("its command did not answer."))?;
        let output = output.map_err(|error| failed(format_args!("its command did not start: {error}")))?;
        serde_json::from_slice(&output.stdout).map_err(|_| failed("its command gave an answer that Skyplane does not know."))
    }

    /// Hands over the file. Returns the number of its dictation, and when it began.
    async fn submit(&self, file: &str, cancel: &CancellationToken) -> Result<(i64, f64), VoiceError> {
        let start = Instant::now();
        loop {
            if cancel.is_cancelled() {
                return Err(failed("stopped."));
            }
            let sent = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs_f64();
            let reply = self.run(&["transcribe", file]).await?;
            if let Some(id) = reply["session_id"].as_i64().filter(|_| reply["ok"] == true) {
                return Ok((id, sent));
            }
            if start.elapsed() > BUSY_LIMIT {
                return Err(failed(error(&reply).unwrap_or("it did not take the sentence.")));
            }
            sleep(BUSY_PAUSE).await;
        }
    }

    /// Waits for the text of dictation `id`, which began at `sent`.
    async fn answer(&self, id: i64, sent: f64) -> Result<String, VoiceError> {
        let start = Instant::now();
        while start.elapsed() < ANSWER_LIMIT {
            let latest = self.run(&["read"]).await?;
            // The numbers start over with its service, so an old dictation can have this one too.
            let is_new = latest["createdAt"].as_f64().is_some_and(|at| at >= sent - CLOCK_TOLERANCE);
            let latest_id = latest["session_id"].as_i64().filter(|_| is_new);
            if latest_id == Some(id) {
                if let Some(error) = error(&latest) {
                    return Err(failed(error));
                }
                if let Some(text) = latest["text"].as_str() {
                    return Ok(text.trim().to_owned());
                }
            } else if latest_id > Some(id) {
                return Err(failed("another dictation came in between. Say it again."));
            }
            sleep(ANSWER_PAUSE).await;
        }
        Err(failed("it gave no text in time."))
    }

    async fn dictate(&self, samples: &[f32], cancel: &CancellationToken) -> Result<String, VoiceError> {
        let _turn = self.queue.lock().await;
        // Only the user can read it, and it goes away with this sentence. The first folder is in memory.
        let folder = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|folder| folder.is_dir());
        let folder = folder.unwrap_or_else(std::env::temp_dir);
        let unsaved = |error: std::io::Error| VoiceError(format!("The sentence could not be saved for Superwhisper: {error}"));
        let mut file = tempfile::Builder::new().prefix("skyplane-").suffix(".wav").tempfile_in(folder).map_err(unsaved)?;
        file.write_all(&wav::encode(samples).map_err(|error| VoiceError(error.to_string()))?).map_err(unsaved)?;
        let path = file.path().to_str().ok_or_else(|| failed("the folder for its files has a name it cannot read."))?;
        let (id, sent) = self.submit(path, cancel).await?;
        self.answer(id, sent).await
    }
}

fn missing() -> VoiceError {
    crate::recognizer::needs("Superwhisper is not installed. Choose another voice")
}

#[async_trait]
impl Recognizer for Superwhisper {
    fn problem(&self) -> Option<VoiceError> {
        (!self.is_installed()).then(missing)
    }

    /// Starts its service, which loads its models.
    async fn prepare(&self) {
        let _ = self.run(&["status"]).await;
    }

    fn takes_unfinished(&self) -> bool {
        false
    }

    async fn transcribe(&self, samples: Arc<[f32]>, cancel: &CancellationToken) -> Result<String, VoiceError> {
        // A file that it has taken cannot be called back. So its turn goes on without us, and the next
        // sentence waits for its end.
        let (own, stop) = (self.clone(), cancel.clone());
        let turn = tokio::spawn(async move { own.dictate(&samples, &stop).await });
        match cancel.run_until_cancelled(turn).await {
            Some(done) => done.unwrap_or_else(|error| Err(failed(error))),
            None => Err(failed("stopped.")),
        }
    }
}
