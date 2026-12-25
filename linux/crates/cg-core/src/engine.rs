//! Runs one instruction at a time: look at the screen, let the model decide, act, look again.
//!
//! What it guarantees:
//! - One turn at a time. A new instruction or an interruption cancels the running turn at once, and
//!   nothing a cancelled turn still does reaches a listener or the store.
//! - No pointer or keyboard input for a screen that has changed since the model saw it. Only a script
//!   goes on: it looks at the screen itself, and is bound to the window that the model saw.
//! - Held keys and buttons are released whenever a turn is interrupted or fails.
//! - How far an instruction got is written down as it goes, so "continue" goes on after an interruption, a
//!   failure or a crash.
//! - Risky actions wait for the user's answer, and forbidden ones never run.

mod ahead;
mod context;
mod direct;
mod early;
mod fence;
mod follow;
mod hand;
mod join;
mod log;
mod observer;
mod perform;
mod progress;
mod proof;
mod repeats;
mod scrolling;
mod turn;
mod undo;
mod watch;

pub use ahead::{Ahead, HeadStart};
pub use watch::{Watch, WatchConfig, WatchEvent};

use crate::capabilities::ProviderCapabilities;
use crate::clock::monotonic_ms;
use crate::memory::{MemoryError, MemoryStore, TaskRecord, TaskState};
use crate::models::{
    ActionOutcome, AssistantState, LatencySummary, PendingConfirmation, SessionMetrics, TokenUsage, TurnEvent, new_id,
};
use crate::ports::{DesktopExecutor, ModelProvider, ScreenCapture};
use crate::safety::SafetyPolicy;
use observer::Observer;
use progress::Progress;
pub(crate) use progress::{adds_nothing, goes_on, shorten};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use watch::Watches;

/// What goes on with the work that was cut off last.
pub const CONTINUE: &str = "Continue";
/// What a reply begins with that tells why the model gave no answer, and why there was no picture of the screen.
pub(crate) const MODEL_ERROR: &str = "Model error: ";
pub(crate) const CAPTURE_ERROR: &str = "Screen capture failed: ";
/// The task needs more steps, and the user did not allow them; "continue" goes on with it all the same.
pub const STEP_LIMIT_REPLY: &str = "Reached the step limit before finishing. Say \"continue\" to keep going.";
/// An export, download or the like outlasts the turn; "continue" goes on watching it.
pub const STILL_WAITING_REPLY: &str = "Still waiting for the task to finish. Say \"continue\" to keep checking.";

#[derive(Debug, Clone)]
pub struct EngineConfig {
    /// Up to this age a decision's frame only has to look roughly the same before input is sent.
    pub max_frame_age: Duration,
    /// Up to this age it may still be used, if the screen is exactly the same. Older is refused.
    pub max_revalidated_frame_age: Duration,
    /// Hash bits that may differ between two frames that count as the same screen.
    pub max_hash_delta: u32,
    /// Look, decide and act rounds in one turn before it asks the user for as many again.
    pub max_steps: usize,
    /// Pause after input before the result is looked at.
    pub settle: Duration,
    /// How long the user must leave mouse and keyboard alone before Skyplane uses them.
    pub user_quiet: Duration,
    /// A streamed frame younger than this starts a turn without a new capture.
    pub max_first_frame_age: Duration,
    /// Time one turn may spend only waiting for something on screen. Such rounds are not steps.
    pub max_wait: Duration,
    /// Pause between looks at something that is still in progress.
    pub progress_poll: Duration,
    /// How often the model may be asked before the user has finished one instruction. Each answer that is
    /// thrown away was paid for all the same, and one that is used saves time only if the talk key is held for
    /// a while after the last word. 0 turns it off.
    pub max_questions_ahead: usize,
    pub observation: ObservationConfig,
    pub watch: WatchConfig,
}

/// Background looks at the screen, which give the next turn a head start.
#[derive(Debug, Clone)]
pub struct ObservationConfig {
    pub poll: Duration,
    pub min_interval: Duration,
    /// An older observation is not given to a turn.
    pub max_age: Duration,
    /// How long looks stop after the user starts to speak.
    pub speech_pause: Duration,
    pub min_hash_delta: u32,
    /// Pause after a failed look; it doubles with each further failure.
    pub base_backoff: Duration,
    pub max_backoff: Duration,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            max_frame_age: Duration::from_secs(8),
            max_revalidated_frame_age: Duration::from_secs(25),
            max_hash_delta: 10,
            max_steps: 14,
            settle: Duration::from_millis(220),
            user_quiet: Duration::from_millis(1_200),
            max_first_frame_age: Duration::from_millis(250),
            max_wait: Duration::from_secs(300),
            progress_poll: Duration::from_secs(1),
            max_questions_ahead: 0,
            observation: ObservationConfig::default(),
            watch: WatchConfig::default(),
        }
    }
}

impl Default for ObservationConfig {
    fn default() -> Self {
        Self {
            poll: Duration::from_secs(1),
            min_interval: Duration::from_secs(6),
            max_age: Duration::from_secs(30),
            speech_pause: Duration::from_secs(4),
            min_hash_delta: 6,
            base_backoff: Duration::from_secs(12),
            max_backoff: Duration::from_secs(60),
        }
    }
}

impl ObservationConfig {
    /// The pause after a failure that follows on so many others.
    fn backoff(&self, failures: u32) -> Duration {
        (self.base_backoff * 2_u32.pow(failures.min(4))).min(self.max_backoff)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnEnd {
    Succeeded,
    /// Ended with the instruction not done, or not known to be done.
    Failed,
    Cancelled,
}

#[derive(Debug, Clone)]
pub struct TurnResult {
    pub turn_id: String,
    pub task_id: i64,
    pub end: TurnEnd,
    pub reply: String,
    pub outcomes: Vec<ActionOutcome>,
    /// Decisions the model made.
    pub steps: usize,
    /// Whether it was cut off, and [`CONTINUE`] goes on with it.
    pub can_continue: bool,
    /// Whether it failed for a reason that may be gone the next time, and not because of a "no".
    pub can_retry: bool,
}

/// The assistant. Dropping it cancels whatever it is doing.
pub struct TurnEngine(Arc<Shared>);

struct Shared {
    screen: Arc<dyn ScreenCapture>,
    desktop: Arc<dyn DesktopExecutor>,
    memory: Arc<MemoryStore>,
    safety: SafetyPolicy,
    config: EngineConfig,
    /// Held while an action runs. A cancelled turn may still be letting go of the pointer when the
    /// next one starts, and the two must not mix their input.
    desktop_in_use: tokio::sync::Mutex<()>,
    state: Mutex<State>,
}

struct State {
    provider: Arc<dyn ModelProvider>,
    listeners: Vec<mpsc::UnboundedSender<TurnEvent>>,
    assistant: AssistantState,
    task: Option<TaskRecord>,
    /// Cancels the running turn.
    turn: Option<CancellationToken>,
    /// How far the running turn has got.
    progress: Option<Progress>,
    paused: bool,
    last_user_input_ms: Option<f64>,
    confirmation: Option<(PendingConfirmation, oneshot::Sender<bool>)>,
    observer: Observer,
    watches: Watches,
    /// The model has answered, or begun to, before the user had finished, and nothing of it was used.
    has_unused_answer: bool,
    /// When a window had come back to the front, because what was opened over it was not wanted.
    went_back_ms: Option<f64>,
    last_scroll: Option<scrolling::LastScroll>,
    /// The last window that went as far as a scroll asked.
    keeps_up: Option<String>,
    /// What "undo that" takes back.
    steps: undo::Steps,
    samples: Samples,
}

#[derive(Default)]
struct Samples {
    voice_to_intent: Vec<f64>,
    intent_to_first_action: Vec<f64>,
    action_to_verification: Vec<f64>,
    cancellation: Vec<f64>,
    turns: usize,
    succeeded: usize,
    cancelled: usize,
    stale_frames: usize,
    input_tokens: u64,
    output_tokens: u64,
}

impl State {
    fn emit(&mut self, event: TurnEvent) {
        self.listeners.retain(|listener| listener.send(event.clone()).is_ok());
    }

    fn set_assistant(&mut self, state: AssistantState) {
        self.assistant = state.clone();
        self.emit(TurnEvent::StateChanged(state));
    }

    /// Whether nothing that the user waits for needs the model now.
    fn may_ask_in_background(&self) -> bool {
        self.turn.is_none() && !self.paused && self.observer.is_free()
    }

    fn count_usage(&mut self, usage: Option<TokenUsage>) {
        let usage = usage.unwrap_or_default();
        self.samples.input_tokens += usage.input_tokens;
        self.samples.output_tokens += usage.output_tokens;
    }
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        // Every change leaves the state valid, so a panic elsewhere does not spoil it.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What an instruction such as "more" or "undo that" refers to.
    fn what_was_last(&self) -> (Option<scrolling::LastScroll>, Option<undo::Done>) {
        let state = self.state();
        (state.last_scroll.clone(), state.steps.last().cloned())
    }

    /// The assistant also works without its memory, for example on a full disk, so a failed write
    /// does not stop a turn.
    fn remember<T>(&self, result: Result<T, MemoryError>) -> Option<T> {
        result.ok()
    }

    fn update_task(&self, id: i64, state: TaskState, summary: Option<&str>) {
        self.remember(self.memory.update_task(id, None, Some(state), summary));
    }
}

impl TurnEngine {
    pub fn new(
        provider: Arc<dyn ModelProvider>,
        screen: Arc<dyn ScreenCapture>,
        desktop: Arc<dyn DesktopExecutor>,
        memory: Arc<MemoryStore>,
        safety: SafetyPolicy,
        config: EngineConfig,
    ) -> Self {
        let state = State {
            provider,
            listeners: Vec::new(),
            assistant: AssistantState::Idle,
            task: None,
            turn: None,
            progress: None,
            paused: false,
            last_user_input_ms: None,
            confirmation: None,
            observer: Observer::default(),
            watches: Watches::default(),
            has_unused_answer: false,
            went_back_ms: None,
            last_scroll: None,
            keeps_up: None,
            steps: undo::Steps::default(),
            samples: Samples::default(),
        };
        Self(Arc::new(Shared {
            screen,
            desktop,
            memory,
            safety,
            config,
            desktop_in_use: tokio::sync::Mutex::new(()),
            state: Mutex::new(state),
        }))
    }

    /// Everything that happens from now on, in order.
    pub fn subscribe(&self) -> mpsc::UnboundedReceiver<TurnEvent> {
        let (sender, receiver) = mpsc::unbounded_channel();
        self.0.state().listeners.push(sender);
        receiver
    }

    pub fn state(&self) -> AssistantState {
        self.0.state().assistant.clone()
    }

    pub fn provider_capabilities(&self) -> ProviderCapabilities {
        self.0.state().provider.capabilities()
    }

    /// Uses another model from the next decision on. Background looks stop.
    pub fn set_provider(&self, provider: Arc<dyn ModelProvider>) {
        let mut state = self.0.state();
        state.provider = provider;
        state.observer.stop();
    }

    // Tasks

    pub fn current_task(&self) -> Option<TaskRecord> {
        self.0.state().task.clone()
    }

    /// Goes back to the last unfinished task, unless there is a current one.
    pub fn resume_last_task(&self) -> Option<TaskRecord> {
        let mut state = self.0.state();
        if state.task.is_none() {
            state.task = self.0.remember(self.0.memory.latest_resumable_task()).flatten();
        }
        state.task.clone()
    }

    /// The instruction that was cut off last, or that is being carried out.
    pub fn unfinished(&self) -> Option<String> {
        let task = self.current_task()?;
        self.0.remember(self.0.memory.unfinished(task.id)).flatten().map(|work| work.instruction)
    }

    pub fn start_new_task(&self, title: &str) -> Result<TaskRecord, MemoryError> {
        let mut state = self.0.state();
        if let Some(previous) = &state.task {
            self.0.update_task(previous.id, TaskState::Paused, None);
        }
        let task = self.0.memory.create_task(title, TaskState::Active, "")?;
        state.task = Some(task.clone());
        Ok(task)
    }

    // Turns

    /// Carries out an instruction and returns when it is done, has failed or was interrupted.
    /// A running turn is cancelled first.
    pub async fn submit(&self, instruction: &str, voice_to_intent_ms: Option<f64>) -> TurnResult {
        self.submit_begun(instruction, voice_to_intent_ms, HeadStart::default()).await
    }

    /// The same for an instruction whose beginning is under way, or done.
    pub async fn submit_begun(&self, instruction: &str, voice_to_intent_ms: Option<f64>, begun: HeadStart) -> TurnResult {
        let shared = &self.0;
        let cancel = CancellationToken::new();
        loop {
            {
                let mut state = shared.state();
                if state.turn.is_none() {
                    state.turn = Some(cancel.clone());
                    state.paused = false;
                    state.observer.cancel_request();
                    state.samples.turns += 1;
                    if let Some(ms) = voice_to_intent_ms {
                        state.samples.voice_to_intent.push(ms);
                        state.emit(TurnEvent::FinalTranscript { text: instruction.to_owned(), voice_to_intent_ms: ms });
                    }
                    break;
                }
            }
            self.interrupt("Preempted by new user instruction").await;
        }
        // On its own task, so a caller that stops waiting does not cut an action in half.
        let turn = tokio::spawn(turn::Turn::new(shared.clone(), cancel, instruction, begun).run());
        turn.await.unwrap_or_else(|failure| match failure.try_into_panic() {
            Ok(panic) => std::panic::resume_unwind(panic),
            // The runtime is shutting down.
            Err(_) => TurnResult {
                turn_id: new_id(),
                task_id: 0,
                end: TurnEnd::Cancelled,
                reply: "Cancelled".into(),
                outcomes: Vec::new(),
                steps: 0,
                can_continue: false,
                can_retry: false,
            },
        })
    }

    /// Cancels the running turn, releases every held key and button, and returns how long that took
    /// in milliseconds. The task stays resumable.
    pub async fn interrupt(&self, reason: &str) -> f64 {
        let shared = &self.0;
        let started = monotonic_ms();
        let turn = {
            let mut state = shared.state();
            state.observer.cancel_request();
            state.confirmation = None;
            let turn = state.turn.take();
            if let Some(turn) = &turn {
                turn.cancel();
            }
            // At once, because the next turn may go on with it.
            shared.cut_off(state.progress.take(), reason);
            turn
        };
        shared.desktop.release_all_held_inputs().await;

        let mut state = shared.state();
        if let (Some(_), Some(task)) = (&turn, &state.task) {
            shared.update_task(task.id, TaskState::Interrupted, Some(&format!("Interrupted: {reason}")));
        }
        let cancel_latency_ms = monotonic_ms() - started;
        state.samples.cancellation.push(cancel_latency_ms);
        state.emit(TurnEvent::Interrupted { reason: reason.to_owned(), cancel_latency_ms });
        // Another turn may have started while the inputs were released.
        if state.turn.is_none() {
            let next = if state.paused { AssistantState::Paused } else { AssistantState::Idle };
            state.set_assistant(next);
        }
        cancel_latency_ms
    }

    /// Tells the engine that the user touched the mouse or keyboard. A running turn gives way.
    pub async fn notify_user_input(&self, is_escape: bool) {
        let running = {
            let mut state = self.0.state();
            state.last_user_input_ms = Some(monotonic_ms());
            state.steps.user_acted();
            state.turn.is_some()
        };
        if running {
            self.interrupt(if is_escape { "Escape" } else { "Manual control" }).await;
        }
    }

    pub async fn pause(&self) {
        self.0.state().paused = true;
        self.interrupt("Paused by user").await;
    }

    pub fn resume(&self) {
        let mut state = self.0.state();
        state.paused = false;
        if state.turn.is_none() {
            state.set_assistant(AssistantState::Idle);
        }
    }

    /// Answers the confirmation with this id. An answer to one that is gone is ignored.
    pub fn respond_to_confirmation(&self, id: &str, approved: bool) {
        let answered = self.0.state().confirmation.take_if(|(pending, _)| pending.id == id);
        if let Some((_, answer)) = answered {
            // The turn may have been cancelled in the meantime and no longer listen.
            let _ = answer.send(approved);
        }
    }

    pub fn metrics(&self) -> SessionMetrics {
        let state = self.0.state();
        let samples = &state.samples;
        SessionMetrics {
            voice_to_intent: LatencySummary::compute(&samples.voice_to_intent),
            intent_to_first_action: LatencySummary::compute(&samples.intent_to_first_action),
            action_to_verification: LatencySummary::compute(&samples.action_to_verification),
            cancellation: LatencySummary::compute(&samples.cancellation),
            total_turns: samples.turns,
            succeeded_turns: samples.succeeded,
            cancelled_turns: samples.cancelled,
            stale_frame_rejections: samples.stale_frames,
            total_input_tokens: samples.input_tokens,
            total_output_tokens: samples.output_tokens,
        }
    }
}

impl Drop for TurnEngine {
    fn drop(&mut self) {
        let mut state = self.0.state();
        state.observer.stop();
        state.watches.stop(|_| true);
        if let Some(turn) = state.turn.take() {
            turn.cancel();
        }
    }
}
