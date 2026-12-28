//! One session with Skydive, which carries out one instruction.

use super::commands::{Batch, DONE, Fate, Hands};
use super::events::{self, Answer, Event, Update};
use super::offer::{Desk, changed, limit_reached, unreachable};
use super::peer::Peer;
use super::told;
use super::video::Video;
use super::view::{View, look};
use crate::prompt;
use cg_core::coordinates::ImageMapping;
use cg_core::models::{ActionOutcome, DesktopAction, DesktopActionKind as Kind, ModelDecision, ScreenFrame, TurnContext};
use cg_core::ports::{ChunkHandler, DecisionChunk, ProviderError};
use cg_core::text::one_line;
use cg_core::trace::{self, Stage};
use serde_json::Value;
use std::collections::HashSet;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::time::{Instant, timeout, timeout_at};

const CREATE_LIMIT: Duration = Duration::from_secs(15);
/// For the first command, and while Skydive is known to be at it.
const ANSWER_LIMIT: Duration = Duration::from_secs(40);
/// Skydive says nothing when its turn ends. This long without a command after the results of the last ones means that.
const QUIET: Duration = Duration::from_secs(8);
/// The same after it told the user something, which it does at the end. In recorded sessions it either went on within
/// 190 ms or not at all.
const QUIET_AFTER_REPLY: Duration = Duration::from_secs(1);
/// Its turn also ends when there is nothing to do for the moment, such as while a page loads, and only a message begins
/// another one. So often in a row it is asked whether something is left to do.
const MOST_REMINDERS: usize = 3;
/// The service refuses a message with 35 results.
const MOST_RESULTS: usize = 16;
/// A move of the pointer or a held key waits this long for the command it belongs to.
const GATHER: Duration = Duration::from_millis(150);
/// Skydive writes the steps of one plan in several messages, at most 90 ms apart. After 150 ms or more without an answer
/// it begins to plan anew.
const SAME_PLAN: Duration = Duration::from_millis(100);
/// The same while a command is still being written.
const WRITING: Duration = Duration::from_secs(2);
/// The most UTF-16 units an instruction may have.
const MAX_INSTRUCTION: usize = 8_192;
const LOOK_AGAIN_MS: i64 = 100;
const SILENT_END: &str = "Skydive ended the task without saying how it went.";
const EARLY_END: &str = "Skydive ended the task before its last action was done.";
const SILENT_STOP: &str = "Skydive went quiet before it said that the task is finished.";

pub struct Session {
    turn: String,
    peer: Peer,
    video: Video,
    inbox: UnboundedReceiver<Event>,
    began: Instant,
    hands: Hands,
    /// Commands whose results the next step brings.
    pending: Vec<(String, Fate)>,
    /// The text that the last step ended with, by the id of its action.
    typed: Option<(String, String)>,
    /// Every command there was, so that none is carried out twice.
    seen: HashSet<String>,
    steps: u64,
    has_said_something: bool,
    /// What it said of a screen that was out of date by then. It counts only if nothing more comes.
    said_late: Vec<String>,
    /// How often in a row it was asked to go on, without an action since.
    reminders: usize,
    /// The next picture comes with the question whether something is left to do.
    is_to_remind: bool,
    /// What Skydive says it is doing.
    label: String,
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
            typed: None,
            seen: HashSet::new(),
            steps: 0,
            has_said_something: false,
            said_late: Vec::new(),
            reminders: 0,
            is_to_remind: false,
            label: String::new(),
            error: None,
        })
    }

    pub fn is_for(&self, context: &TurnContext) -> bool {
        self.turn == context.turn_id
    }

    pub async fn step(&mut self, context: &TurnContext, on_chunk: ChunkHandler<'_>) -> Result<ModelDecision, ProviderError> {
        self.hands.look(context.frame.image_width, context.frame.image_height);
        let is_first = self.steps == 0;
        self.steps += 1;
        let mut late = Batch::default();
        let mut is_closed = false;
        if !is_first {
            let outcomes = &context.previous_outcomes;
            self.hands.keep_announcement(|action| outcomes.iter().any(|one| one.action_id == action && one.succeeded));
            // What came since the last step was meant for the screen before it, and so is the rest of a plan that began then.
            let mut deadline = Instant::now();
            while let Ok(Some(event)) = timeout_at(deadline, self.inbox.recv()).await {
                match event {
                    Event::Commands(updates) => {
                        let is_writing = matches!(updates.last(), Some(Update::Writing));
                        deadline = Instant::now() + if is_writing { WRITING } else { SAME_PLAN };
                        for (id, command) in self.new_commands(updates) {
                            self.hands.take_late(id, &command, &mut late);
                        }
                    }
                    Event::Label(label) => self.label = label,
                    Event::Error(code) => self.error = Some(code),
                    // It may close the session once it has said how the task went.
                    Event::Closed if late.is_over || !late.said.is_empty() => is_closed = true,
                    event => self.handle_late(event).await?,
                }
                if late.is_over || is_closed {
                    break;
                }
            }
            let has_planned_again = late.commands.iter().any(|(_, fate)| *fate == Fate::Known(Answer::Skipped));
            if let Some((action, text)) = self.typed.take()
                && has_planned_again
                && outcomes.iter().any(|one| one.action_id == action && one.succeeded)
            {
                self.hands.plans_again_after(text);
            }
            let is_done =
                self.pending.iter().all(|(_, fate)| !matches!(answer(fate, outcomes), Answer::Skipped | Answer::Failed));
            if (late.is_over || is_closed) && !is_done {
                return Err(told(EARLY_END));
            }
            if is_closed {
                self.pending.clear();
                late.commands.clear();
                late.is_over = true;
                return self.decision(late, context.frame.clone()).await;
            }
            // The picture first, so that Skydive does not go on from the old one.
            self.video.show(context.frame.jpeg.clone()).await.map_err(|error| told(error.to_string()))?;
            // A plan that came meanwhile shows that it is still at it.
            let is_quiet = std::mem::take(&mut self.is_to_remind) && late.commands.is_empty();
            // What it called done was the screen before.
            let is_to_remind = std::mem::take(&mut late.is_called_done) || is_quiet;
            let mut commands = std::mem::take(&mut self.pending);
            commands.append(&mut late.commands);
            self.report(commands, &context.previous_outcomes).await?;
            if is_to_remind {
                self.peer.send(&events::instruction(&reminder())).await.map_err(|_| lost())?;
            }
            trace::mark(Stage::RequestSent);
            if !late.is_over {
                self.said_late = std::mem::take(&mut late.said);
            }
        }
        let (batch, seen) = if late.is_over {
            (late, context.frame.clone())
        } else {
            let patience = if is_first { ANSWER_LIMIT } else { QUIET };
            let (mut batch, seen) = self.listen(late, patience, context, on_chunk).await?;
            let said_late = std::mem::take(&mut self.said_late);
            if batch.actions.is_empty() && batch.said.is_empty() {
                batch.said = said_late;
            }
            (batch, seen)
        };
        self.decision(batch, seen).await
    }

    async fn handle_late(&mut self, event: Event) -> Result<(), ProviderError> {
        match event {
            Event::SafetyFinished { is_allowed: false, why } => Err(blocked(&why)),
            Event::Closed => Err(self.error.take().map_or_else(lost, |code| reported(&code))),
            Event::ToolCall(id) => self.peer.send(&events::no_such_tool(&id)).await.map_err(|_| lost()),
            _ => Ok(()),
        }
    }

    /// The commands that are complete and were not there before.
    fn new_commands(&mut self, updates: Vec<Update>) -> Vec<(String, Value)> {
        let ready = updates.into_iter().filter_map(|update| match update {
            Update::Ready { id, command } => Some((id, command)),
            Update::Writing => None,
        });
        ready.filter(|(id, _)| self.seen.insert(id.clone())).collect()
    }

    /// Takes commands until there is something to do, or nothing more to come. Meanwhile Skydive sees the screen as it
    /// goes on. Returns the commands with the screen that they are for.
    async fn listen(
        &mut self,
        mut batch: Batch,
        patience: Duration,
        context: &TurnContext,
        on_chunk: ChunkHandler<'_>,
    ) -> Result<(Batch, ScreenFrame), ProviderError> {
        let mut deadline = Instant::now() + patience;
        let mut view = View::new(context.frame.clone());
        let mut seen = context.frame.clone();
        // Skydive is in the middle of an answer or a drag. A new picture would be none that it rests on.
        let mut is_answering = self.hands.is_dragging();
        let mut next_look = Box::pin(look(context.live.as_ref()));
        loop {
            let event = tokio::select! {
                biased;
                event = timeout_at(deadline, self.inbox.recv()) => event,
                frame = &mut next_look, if !is_answering => {
                    next_look.set(look(context.live.as_ref()));
                    self.hands.look(frame.image_width, frame.image_height);
                    view.show(frame, &self.video).await.map_err(|error| told(error.to_string()))?;
                    continue;
                }
            };
            let event = match event {
                Ok(event) => event.unwrap_or(Event::Closed),
                Err(_) => {
                    self.hands.settle(&mut batch);
                    if batch.actions.is_empty() && !batch.commands.is_empty() {
                        // Only keys were held. Skydive may wait to hear that before it goes on.
                        self.report(std::mem::take(&mut batch.commands), &[]).await?;
                        deadline = Instant::now() + QUIET;
                        is_answering = self.hands.is_dragging();
                        continue;
                    }
                    if !is_answering {
                        seen = view.seen();
                    }
                    return Ok((batch, seen));
                }
            };
            let patience = match event {
                Event::Commands(updates) => {
                    if !is_answering {
                        seen = view.seen();
                        // One that has begun is from before the answer.
                        next_look.set(look(context.live.as_ref()));
                    }
                    // The end of a command can come in one message with what was written of it before.
                    let is_writing = matches!(updates.last(), Some(Update::Writing));
                    for (id, command) in self.new_commands(updates) {
                        self.hands.take(id, &command, &mut batch);
                    }
                    // After a failure it may have said so before it heard of that, and still go on.
                    let has_worked = context.previous_outcomes.iter().all(|one| one.succeeded);
                    batch.is_over |= batch.is_called_done && batch.actions.is_empty() && has_worked;
                    if batch.is_over {
                        self.hands.settle(&mut batch);
                        return Ok((batch, seen));
                    }
                    is_answering = is_writing || batch.is_waiting() || !batch.actions.is_empty() || self.hands.is_dragging();
                    if batch.actions.is_empty() && !batch.is_waiting() {
                        // Nothing has to be done for these, and Skydive may wait to hear that.
                        self.report(std::mem::take(&mut batch.commands), &[]).await?;
                    }
                    if is_writing && (batch.is_waiting() || !batch.actions.is_empty()) {
                        WRITING
                    } else if batch.is_waiting() {
                        GATHER
                    } else if !batch.actions.is_empty() {
                        SAME_PLAN
                    } else if is_writing {
                        ANSWER_LIMIT
                    } else if batch.said.is_empty() {
                        QUIET
                    } else {
                        QUIET_AFTER_REPLY
                    }
                }
                Event::Label(label) => {
                    self.label.clone_from(&label);
                    on_chunk(DecisionChunk::StatusLabel(label));
                    if batch.is_waiting() || !batch.said.is_empty() || !batch.actions.is_empty() {
                        continue;
                    }
                    QUIET
                }
                // It checks what it is about to write. What is there already has passed.
                Event::SafetyStarted | Event::SafetyFinished { is_allowed: true, .. } if !batch.actions.is_empty() => continue,
                Event::SafetyStarted => ANSWER_LIMIT,
                Event::SafetyFinished { is_allowed: true, .. } => QUIET,
                Event::SafetyFinished { why, .. } => return Err(blocked(&why)),
                Event::ToolCall(id) => {
                    self.peer.send(&events::no_such_tool(&id)).await.map_err(|_| lost())?;
                    continue;
                }
                Event::Error(code) => {
                    self.error = Some(code);
                    continue;
                }
                Event::Created { .. } => continue,
                // It may close the session once it has said how the task went.
                Event::Closed if !batch.said.is_empty() || batch.actions.is_empty() && !self.said_late.is_empty() => {
                    batch.commands.clear();
                    batch.is_over = true;
                    return Ok((batch, seen));
                }
                Event::Closed => return Err(self.error.take().map_or_else(lost, |code| reported(&code))),
            };
            deadline = Instant::now() + patience;
        }
    }

    /// `seen` is the screen that the commands are for.
    async fn decision(&mut self, mut batch: Batch, seen: ScreenFrame) -> Result<ModelDecision, ProviderError> {
        batch.actions.iter_mut().for_each(|action| explain(action, &seen));
        let seen = Some(Box::new(seen));
        let status_label = if self.label.is_empty() { "Working".into() } else { self.label.clone() };
        let spoken_reply = batch.said.join("\n");
        self.has_said_something |= !spoken_reply.is_empty();
        let reply = if self.has_said_something { spoken_reply.clone() } else { SILENT_END.into() };
        // Once it is finished, Skydive may go on to look at the screen from time to time.
        let only_waits = batch.actions.iter().all(|action| action.kind == Kind::Wait);
        if batch.is_over && !only_waits {
            // If the last actions fail, the engine asks again, and a new session hears of it.
            let actions = batch.actions;
            return Ok(ModelDecision { spoken_reply: reply, status_label, actions, done: true, seen, ..Default::default() });
        }
        let is_silent = !batch.is_over && batch.actions.is_empty() && batch.said.is_empty();
        if is_silent && self.steps > 1 && self.error.is_none() && self.reminders < MOST_REMINDERS {
            // The engine has to look at the screen again first, which it does after any action.
            self.reminders += 1;
            self.is_to_remind = true;
            batch.actions.push(DesktopAction { duration_ms: Some(LOOK_AGAIN_MS), ..DesktopAction::new(Kind::Wait) });
        } else if !only_waits {
            self.reminders = 0;
        }
        // What it called done in one plan with a wait, it has not seen after that.
        let has_ended = batch.actions.is_empty() || !batch.said.is_empty() && !batch.is_called_done;
        if batch.is_over || only_waits && has_ended {
            if let Some(code) = self.error.take().filter(|_| spoken_reply.is_empty()) {
                return Err(reported(&code));
            }
            if self.steps == 1 && !self.has_said_something && !batch.is_over {
                return Err(told("Skydive did not answer."));
            }
            if !self.has_said_something && !batch.is_over {
                return Err(told(SILENT_STOP));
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
        self.is_to_remind |= batch.is_called_done;
        self.pending = batch.commands;
        self.typed = batch.actions.last().and_then(|last| Some((last.id.clone(), last.text.clone()?)));
        self.video.hold().await;
        let actions = batch.actions;
        Ok(ModelDecision { spoken_reply, status_label, actions, needs_verification: true, seen, ..Default::default() })
    }

    /// Tells what became of the commands.
    async fn report(&self, commands: Vec<(String, Fate)>, outcomes: &[ActionOutcome]) -> Result<(), ProviderError> {
        if commands.is_empty() {
            return Ok(());
        }
        let micros = self.began.elapsed().as_micros() as u64;
        let results: Vec<_> =
            commands.into_iter().map(|(id, fate)| events::result(&id, answer(&fate, outcomes), micros)).collect();
        for results in results.chunks(MOST_RESULTS) {
            self.peer.send(&events::results(results, self.hands.held())).await.map_err(|_| lost())?;
        }
        Ok(())
    }
}

/// Adds to the reason of a click what is named at its place. The safety rules go by the reason, and Skydive may have
/// left out that something gets deleted or bought.
fn explain(action: &mut DesktopAction, frame: &ScreenFrame) {
    const MOST_NAMES: usize = 2;
    if !matches!(action.kind, Kind::Click | Kind::DoubleClick | Kind::RightClick | Kind::Drag) {
        return;
    }
    let (Some(controls), mapping) = (&frame.controls, ImageMapping::from(frame)) else { return };
    let places = [action.start(), action.end()].into_iter().flatten().map(|place| mapping.to_screen(place));
    for place in places {
        let mut there: Vec<_> = controls.named.iter().filter_map(|control| Some((control, control.place?))).collect();
        there.retain(|(control, area)| area.contains(place) && !control.label.trim().is_empty());
        there.sort_by(|(_, a), (_, b)| (a.width * a.height).total_cmp(&(b.width * b.height)));
        for (control, _) in there.into_iter().take(MOST_NAMES) {
            let gap = if action.reason.is_empty() { "" } else { " " };
            action.reason.push_str(&format!("{gap}“{}”", one_line(&control.label, 80)));
        }
    }
}

fn reminder() -> String {
    format!(
        "This is how the screen looks now. If something of the task is left, go on with it. If something still has to load, \
         send only a sleep command. If the task is finished, or cannot be, say so in one short text1 that begins with \
         \"{DONE} \"."
    )
}

fn blocked(why: &str) -> ProviderError {
    told(format!("Skydive's own safety check stopped this. {}", one_line(why, 200)).trim_end())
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
        "model_not_found" => told("This ChatGPT account cannot use this Skydive model. Choose another one in Settings, Agent."),
        "invalid_session" | "invalid_value" => changed(),
        _ => told(format!("Skydive reported an error ({code}).")),
    }
}
