//! One session with Skydive, which carries out one instruction.

use super::commands::{Batch, Fate, Hands};
use super::events::{self, Answer, Event, Update};
use super::offer::{Desk, changed, limit_reached, unreachable};
use super::peer::Peer;
use super::told;
use super::video::Video;
use crate::prompt;
use cg_core::models::{ActionOutcome, DesktopActionKind as Kind, ModelDecision, TurnContext};
use cg_core::ports::{ChunkHandler, DecisionChunk, ProviderError};
use cg_core::trace::{self, Stage};
use std::collections::HashSet;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::time::{Instant, timeout, timeout_at};

const CREATE_LIMIT: Duration = Duration::from_secs(15);
/// For the first command, and while Skydive is known to be at it.
const ANSWER_LIMIT: Duration = Duration::from_secs(40);
/// Skydive says nothing when its turn ends. This long without a command after the results of the last ones means that.
const QUIET: Duration = Duration::from_secs(8);
/// The same after it told the user something, which it does at the end.
const QUIET_AFTER_REPLY: Duration = Duration::from_millis(1_500);
/// A move of the pointer or a held key waits this long for the command it belongs to.
const GATHER: Duration = Duration::from_millis(150);
/// The most UTF-16 units an instruction may have.
const MAX_INSTRUCTION: usize = 8_192;
const SILENT_END: &str = "Skydive ended the task without saying how it went.";

pub struct Session {
    turn: String,
    peer: Peer,
    video: Video,
    inbox: UnboundedReceiver<Event>,
    began: Instant,
    hands: Hands,
    /// Commands whose results the next step brings.
    pending: Vec<(String, Fate)>,
    /// Every command there was, so that none is carried out twice.
    seen: HashSet<String>,
    steps: u64,
    has_said_something: bool,
    /// The service reported an error, which does not have to be the end.
    error: Option<String>,
}

impl Session {
    pub async fn open(desk: &Desk, context: &TurnContext) -> Result<Self, ProviderError> {
        if context.frame.jpeg.is_empty() {
            return Err(told("Skydive needs to see the screen. Share it first."));
        }
        let text = prompt::instruction(context);
        if text.encode_utf16().count() > MAX_INSTRUCTION {
            return Err(told("This instruction is too long for Skydive."));
        }
        desk.check_open()?;
        let account = desk.account()?;
        let (companion, offer) = tokio::join!(desk.companion(&account), Peer::offer());
        let (companion, (peer, track, mut inbox, sdp)) = (companion?, offer.map_err(|_| unreachable())?);
        let began = Instant::now();
        let opening = desk.open(&account, companion, context, &sdp).await?;
        peer.accept(opening.sdp).await.map_err(|_| changed())?;
        timeout(CREATE_LIMIT, created(&mut inbox, &opening.session)).await.map_err(|_| unreachable())??;
        let video = Video::start(track, context.frame.jpeg.clone()).await.map_err(|error| told(error.to_string()))?;
        peer.send(&events::instruction(&text)).await.map_err(|_| lost())?;
        trace::mark(Stage::RequestSent);
        Ok(Self {
            turn: context.turn_id.clone(),
            peer,
            video,
            inbox,
            began,
            hands: Hands::default(),
            pending: Vec::new(),
            seen: HashSet::new(),
            steps: 0,
            has_said_something: false,
            error: None,
        })
    }

    pub fn is_for(&self, context: &TurnContext) -> bool {
        self.turn == context.turn_id
    }

    pub fn steps(&self) -> u64 {
        self.steps
    }

    pub async fn step(&mut self, context: &TurnContext, on_chunk: ChunkHandler<'_>) -> Result<ModelDecision, ProviderError> {
        self.hands.look(context.frame.image_width, context.frame.image_height);
        let is_first = self.steps == 0;
        self.steps += 1;
        if !is_first {
            // The picture first, so that Skydive does not go on from the old one.
            self.video.show(context.frame.jpeg.clone()).await.map_err(|error| told(error.to_string()))?;
            let pending = std::mem::take(&mut self.pending);
            self.report(pending, &context.previous_outcomes).await?;
            trace::mark(Stage::RequestSent);
        }
        let batch = self.listen(if is_first { ANSWER_LIMIT } else { QUIET }, on_chunk).await?;
        self.decision(batch).await
    }

    /// Takes commands until there is something to do, or nothing more to come.
    async fn listen(&mut self, patience: Duration, on_chunk: ChunkHandler<'_>) -> Result<Batch, ProviderError> {
        let mut batch = Batch::default();
        let mut deadline = Instant::now() + patience;
        loop {
            let event = match timeout_at(deadline, self.inbox.recv()).await {
                Ok(event) => event.unwrap_or(Event::Closed),
                Err(_) => {
                    self.hands.settle(&mut batch);
                    if batch.actions.is_empty() && !batch.commands.is_empty() && !batch.is_over && batch.said.is_empty() {
                        // Only keys were held. Skydive may wait to hear that before it goes on.
                        self.report(std::mem::take(&mut batch.commands), &[]).await?;
                        deadline = Instant::now() + QUIET;
                        continue;
                    }
                    return Ok(batch);
                }
            };
            let patience = match event {
                Event::Commands(updates) => {
                    let is_writing = updates.iter().any(|update| matches!(update, Update::Writing));
                    for update in updates {
                        if let Update::Ready { id, command } = update
                            && self.seen.insert(id.clone())
                        {
                            self.hands.take(id, &command, &mut batch);
                        }
                    }
                    if batch.is_over || !batch.actions.is_empty() && !batch.is_waiting() {
                        self.hands.settle(&mut batch);
                        return Ok(batch);
                    }
                    if batch.is_waiting() {
                        GATHER
                    } else if is_writing {
                        ANSWER_LIMIT
                    } else if batch.said.is_empty() {
                        QUIET
                    } else {
                        QUIET_AFTER_REPLY
                    }
                }
                Event::Label(label) => {
                    on_chunk(DecisionChunk::StatusLabel(label));
                    continue;
                }
                Event::SafetyStarted => ANSWER_LIMIT,
                Event::SafetyFinished { is_allowed: true, .. } => QUIET,
                Event::SafetyFinished { why, .. } => {
                    let why = cg_core::text::one_line(&why, 200);
                    return Err(told(format!("Skydive's own safety check stopped this. {why}").trim_end()));
                }
                Event::ToolCall(id) => {
                    self.peer.send(&events::no_such_tool(&id)).await.map_err(|_| lost())?;
                    continue;
                }
                Event::Error(code) => {
                    self.error = Some(code);
                    continue;
                }
                Event::Created { .. } => continue,
                Event::Closed => return Err(self.error.take().map_or_else(lost, |code| reported(&code))),
            };
            deadline = Instant::now() + patience;
        }
    }

    async fn decision(&mut self, mut batch: Batch) -> Result<ModelDecision, ProviderError> {
        let spoken_reply = batch.said.join("\n");
        self.has_said_something |= !spoken_reply.is_empty();
        let reply = if self.has_said_something { spoken_reply.clone() } else { SILENT_END.into() };
        // Once it is finished, Skydive may go on to look at the screen from time to time.
        let only_waits = batch.actions.iter().all(|action| action.kind == Kind::Wait);
        if batch.is_over && !only_waits {
            // If the last actions fail, the engine asks again, and a new session hears of it.
            return Ok(ModelDecision { spoken_reply: reply, actions: batch.actions, done: true, ..Default::default() });
        }
        if batch.is_over || only_waits && (batch.actions.is_empty() || !batch.said.is_empty()) {
            if let Some(code) = self.error.take().filter(|_| spoken_reply.is_empty()) {
                return Err(reported(&code));
            }
            if self.steps == 1 && !self.has_said_something && !batch.is_over {
                return Err(told("Skydive did not answer."));
            }
            // Waiting that was cut short is no failure.
            batch.commands.iter_mut().for_each(|(_, fate)| {
                if let Fate::Of(_) = fate {
                    *fate = Fate::Known(Answer::Done);
                }
            });
            self.report(batch.commands, &[]).await?;
            return Ok(ModelDecision { spoken_reply: reply, status_label: "Done".into(), done: true, ..Default::default() });
        }
        self.pending = batch.commands;
        Ok(ModelDecision { spoken_reply, actions: batch.actions, needs_verification: true, ..Default::default() })
    }

    /// Tells what became of the commands.
    async fn report(&self, commands: Vec<(String, Fate)>, outcomes: &[ActionOutcome]) -> Result<(), ProviderError> {
        if commands.is_empty() {
            return Ok(());
        }
        let micros = self.began.elapsed().as_micros() as u64;
        let results = commands.into_iter().map(|(id, fate)| events::result(&id, answer(&fate, outcomes), micros)).collect();
        self.peer.send(&events::results(results, self.hands.held())).await.map_err(|_| lost())
    }
}

fn answer(fate: &Fate, outcomes: &[ActionOutcome]) -> Answer {
    let action = match fate {
        Fate::Open => return Answer::Skipped,
        Fate::Known(answer) => return *answer,
        Fate::Of(action) => action,
    };
    match outcomes.iter().rev().find(|outcome| outcome.action_id == *action) {
        Some(outcome) if outcome.succeeded => Answer::Done,
        Some(outcome) if !outcome.skipped_due_to_stale_frame && !outcome.cancelled => Answer::Failed,
        // The engine wants a new look before it goes on with the rest.
        _ => Answer::Skipped,
    }
}

async fn created(inbox: &mut UnboundedReceiver<Event>, session: &str) -> Result<(), ProviderError> {
    loop {
        match inbox.recv().await {
            Some(Event::Created { session: created }) if created == session => return Ok(()),
            Some(Event::Created { .. }) => return Err(changed()),
            Some(Event::Error(code)) => return Err(reported(&code)),
            Some(Event::Closed) | None => return Err(unreachable()),
            Some(_) => {}
        }
    }
}

fn lost() -> ProviderError {
    told("The connection to Skydive was lost.")
}

fn reported(code: &str) -> ProviderError {
    match code {
        "rate_limit_exceeded" => limit_reached(None),
        "invalid_session" | "invalid_value" => changed(),
        _ => told(format!("Skydive reported an error ({code}).")),
    }
}
