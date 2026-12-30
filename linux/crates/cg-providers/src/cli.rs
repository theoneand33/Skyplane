//! Model providers that are command-line tools the user has signed in to.
//!
//! Starting such a tool takes seconds, so [`CliProvider`] keeps one process running between turns.
//! What differs between the tools is an [`Agent`]: [`acp`], [`claude`] and [`codex`].

pub mod acp;
pub mod claude;
pub mod codex;
mod json_lines;
mod process;
mod rpc;
mod subscription;

pub use process::Program;
pub use subscription::{SUBSCRIPTIONS, Subscription};

use crate::decision::{self, Answer, DecisionStream, Places};
use crate::prompt::{self, Controls, Known};
use async_trait::async_trait;
use cg_core::capabilities::{ProviderCapabilities, ProviderHealth};
use cg_core::models::{ModelDecision, TurnContext};
use cg_core::ports::{ChunkHandler, ModelProvider, ProviderError};
use cg_core::secrets;
use cg_core::trace::{self, Stage};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

/// Turns before a conversation is started anew, so that it stays short and fast.
const MAX_TURNS: u32 = 14;
const START_LIMIT: Duration = Duration::from_secs(30);
const TURN_LIMIT: Duration = Duration::from_secs(40);
const INTERRUPT_LIMIT: Duration = Duration::from_secs(1);
const HEALTH_LIMIT: Duration = Duration::from_secs(8);

/// One step's message and screenshot. The picture is empty when there is none.
#[derive(Debug, Clone)]
pub struct Question {
    pub text: String,
    pub jpeg: Arc<[u8]>,
}

/// Receives the pieces of an answer while it is written.
pub type TextHandler<'a> = &'a mut (dyn FnMut(&str) + Send);

/// How to speak with one tool.
#[async_trait]
pub trait Agent: Send + Sync + 'static {
    /// A running process with a conversation. Dropping it stops the process.
    type Session: Send;

    fn capabilities(&self) -> ProviderCapabilities;
    async fn health(&self) -> ProviderHealth;
    async fn start(&self) -> Result<Self::Session, ProviderError>;
    /// Replaces a long conversation with an empty one.
    async fn renew(&self, session: Self::Session) -> Result<Self::Session, ProviderError>;
    fn is_usable(&self, session: &mut Self::Session) -> bool;
    /// May be cancelled at any point; [`Agent::interrupt`] follows then.
    async fn ask(
        &self,
        session: &mut Self::Session,
        question: &Question,
        on_text: TextHandler<'_>,
    ) -> Result<Answer, ProviderError>;
    /// Stops the current answer. Returns whether the session can be used for another question.
    async fn interrupt(&self, session: &mut Self::Session) -> bool;
    /// Rejects answers that show the tool did something else than decide.
    fn check(&self, _text: &str, _decision: &ModelDecision, _context: &TurnContext) -> Result<(), ProviderError> {
        Ok(())
    }
}

pub struct CliProvider<A: Agent>(Arc<Inner<A>>);

struct Inner<A: Agent> {
    agent: A,
    /// How a kept conversation is told the controls.
    tells: Controls,
    warm: Mutex<Option<Warm<A::Session>>>,
}

struct Warm<S> {
    session: S,
    turns: u32,
    /// The controls that the last answered question told about. A stopped question may not have arrived.
    known: Known,
}

impl<A: Agent> CliProvider<A> {
    pub fn new(agent: A) -> Self {
        Self::telling(agent, Controls::Whole)
    }

    /// Every conversation gets the whole list of controls once, and then as `tells` says.
    pub fn telling(agent: A, tells: Controls) -> Self {
        Self(Arc::new(Inner { agent, tells, warm: Mutex::new(None) }))
    }
}

impl<A: Agent> Inner<A> {
    /// Replaces a conversation that has become too long, before the next question needs it.
    async fn renew_if_long(&self) {
        let mut warm = self.warm.lock().await;
        if warm.as_ref().is_some_and(|kept| kept.turns >= MAX_TURNS) {
            // If it fails, the next question tries again and reports it.
            let _ = self.ready(&mut warm).await;
        }
    }

    /// Makes sure that a session is ready, reusing the running one if it still works.
    async fn ready<'w>(&self, warm: &'w mut Option<Warm<A::Session>>) -> Result<&'w mut Warm<A::Session>, ProviderError> {
        let is_usable = |kept: &mut Warm<A::Session>| self.agent.is_usable(&mut kept.session);
        let kept = warm.take().and_then(|mut kept| is_usable(&mut kept).then_some(kept));
        let start = async {
            Ok(match kept {
                Some(kept) if kept.turns < MAX_TURNS => kept,
                Some(kept) => Warm { session: self.agent.renew(kept.session).await?, turns: 0, known: Known::default() },
                None => Warm { session: self.agent.start().await?, turns: 0, known: Known::default() },
            })
        };
        let ready =
            timeout(START_LIMIT, start).await.map_err(|_| ProviderError::Other("The command did not start in time".into()))??;
        Ok(warm.insert(ready))
    }

    async fn ask(
        &self,
        warm: &mut Option<Warm<A::Session>>,
        context: &TurnContext,
        stream: &mut DecisionStream,
        on_chunk: ChunkHandler<'_>,
        cancel: &CancellationToken,
    ) -> Result<(Answer, Places), ProviderError> {
        let current = cancel.run_until_cancelled(self.ready(warm)).await.ok_or(ProviderError::Cancelled)??;
        // One that is stopped stays in the conversation too.
        current.turns += 1;
        let message = prompt::for_next_step(context, self.tells, &current.known);
        current.known = message.known.forgotten();
        *stream = DecisionStream::placed(message.places.clone());
        let on_text = &mut |text: &str| stream.feed(text).into_iter().for_each(on_chunk);
        let question = Question { text: message.text, jpeg: context.picture() };
        let ask = timeout(TURN_LIMIT, self.agent.ask(&mut current.session, &question, on_text));
        match cancel.run_until_cancelled(ask).await {
            Some(Ok(Ok(answer))) => {
                current.known = message.known;
                Ok((answer, message.places))
            }
            Some(Ok(Err(error))) => {
                *warm = None;
                Err(error)
            }
            Some(Err(_)) => {
                *warm = None;
                Err(ProviderError::Other("The model took too long to answer".into()))
            }
            None => {
                let interrupt = timeout(INTERRUPT_LIMIT, self.agent.interrupt(&mut current.session));
                if interrupt.await != Ok(true) {
                    *warm = None;
                }
                Err(ProviderError::Cancelled)
            }
        }
    }
}

#[async_trait]
impl<A: Agent> ModelProvider for CliProvider<A> {
    fn capabilities(&self) -> ProviderCapabilities {
        self.0.agent.capabilities()
    }

    async fn health_check(&self) -> ProviderHealth {
        self.0.agent.health().await
    }

    async fn decide(
        &self,
        context: &TurnContext,
        on_chunk: ChunkHandler<'_>,
        cancel: &CancellationToken,
    ) -> Result<ModelDecision, ProviderError> {
        // A cancelled turn lets go of the session within moments.
        let mut warm = cancel.run_until_cancelled(self.0.warm.lock()).await.ok_or(ProviderError::Cancelled)?;
        loop {
            let was_warm = warm.is_some();
            let mut stream = DecisionStream::default();
            let answer = self.0.ask(&mut warm, context, &mut stream, on_chunk, cancel).await;
            if warm.as_ref().is_some_and(|kept| kept.turns >= MAX_TURNS) {
                let inner = self.0.clone();
                tokio::spawn(async move { inner.renew_if_long().await });
            }
            match answer {
                Ok((answer, places)) => {
                    trace::mark(Stage::AnswerComplete);
                    let text = answer.text.clone();
                    let decision = decision::parse_placed(answer, &places)?;
                    self.0.agent.check(&text, &decision, context)?;
                    return Ok(decision);
                }
                // A process that waited since the last turn can have lost its connection or its
                // sign-in. A new one cannot fail for that reason, so there is no second repeat.
                Err(ProviderError::Other(_)) if was_warm && !stream.has_begun() => {}
                Err(error) => return Err(error),
            }
        }
    }

    async fn warm_up(&self) {
        // A failure shows up again, with someone to tell it to, at the first question.
        let _ = self.0.ready(&mut *self.0.warm.lock().await).await;
    }

    async fn shutdown(&self) {
        *self.0.warm.lock().await = None;
    }
}

/// A status command that did not say whether the user is signed in.
fn failed(output: &process::Output) -> ProviderError {
    let said = if output.stderr.trim().is_empty() { &output.stdout } else { &output.stderr };
    ProviderError::Other(if said.trim().is_empty() { "The command gave no answer".into() } else { tidy(said) })
}

/// One line of a tool's error text, without credentials or the user's home folder.
fn tidy(text: &str) -> String {
    const MAX_CHARS: usize = 240;
    let mut words = Vec::new();
    let mut previous = String::new();
    for word in text.split_whitespace() {
        let lower = word.to_lowercase();
        let announced = matches!(previous.as_str(), "bearer" | "bearer:" | "token:" | "token=");
        let secret = announced
            || lower.contains("sk-")
            || secrets::find(word).is_some()
            || (lower.starts_with("token=") && lower != "token=");
        words.push(if secret { "[redacted]" } else { word });
        previous = lower;
    }
    let mut line = words.join(" ");
    if let Some(home) = std::env::home_dir().and_then(|home| home.into_os_string().into_string().ok())
        && home.len() > 1
    {
        line = line.replace(&home, "~");
    }
    match line.char_indices().nth(MAX_CHARS) {
        Some((end, _)) => format!("{}...", &line[..end]),
        None => line,
    }
}
