//! Instructions, the turns that carry them out, and the user's answers to them.

use super::{ActivityKind, Actor, AssistantState, Cue, Instruction, Message, Origin, Signal};
use crate::confirmation::{ConfirmationReply, classify, looks_spanish};
use crate::engine::{Ahead, Fault, HeadStart, Source, TurnEnd, TurnResult, shorten};
use crate::memory::LogKind;
use crate::models::{DesktopActionKind as Kind, TurnEvent};
use crate::phrases::{adds_nothing, goes_on};
use crate::trace::{self, Stage};
use std::time::Duration;
use tokio::sync::oneshot::{self, error::TryRecvError};

/// Time for the window the user came from to get the keyboard back.
const FOCUS_RETURN: Duration = Duration::from_millis(120);
const MAX_LABEL_LENGTH: usize = 34;

/// The current turn. Dropping it interrupts the engine.
pub(super) struct Running {
    id: u64,
    instruction: Instruction,
    /// Takes the reason for an interruption.
    stop: oneshot::Sender<&'static str>,
    /// The answer that is already on the screen.
    said: Option<String>,
    /// Whether the engine has it.
    has_begun: bool,
}

impl Actor {
    /// Text from the composer: an answer to a pending confirmation, or an instruction.
    pub(super) fn submit(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        trace::mark(Stage::Submitted);
        self.write_history(LogKind::Asked, text);
        if !self.answered(text) {
            self.instruct(Instruction { text: text.to_owned(), origin: Origin::Typed });
        }
    }

    /// Takes `text` as an answer to the pending confirmation. False if it is something else.
    pub(super) fn answered(&mut self, text: &str) -> bool {
        let Some(confirmation) = &self.view.confirmation else { return false };
        let (id, reply) = (confirmation.request.id.clone(), classify(text, Some(&confirmation.request)));
        // The "stop" in it is no answer, and the question stays.
        if self.is_about_watching(text) {
            return true;
        }
        match reply {
            ConfirmationReply::Approve => self.answer(&id, true),
            ConfirmationReply::Deny => self.answer(&id, false),
            ConfirmationReply::Ambiguous => {
                self.spanish = looks_spanish(text, self.spanish);
                self.ask_again();
            }
            ConfirmationReply::NewInstruction => return false,
        }
        true
    }

    pub(super) fn answer(&mut self, id: &str, approved: bool) {
        if self.view.confirmation.as_ref().is_none_or(|confirmation| confirmation.request.id != id) {
            return;
        }
        self.set_confirmation(None);
        self.view.page = None;
        let (engine, id) = (self.engine.clone(), id.to_owned());
        tokio::spawn(async move {
            if approved {
                tokio::time::sleep(FOCUS_RETURN).await;
            }
            engine.respond_to_confirmation(&id, approved);
        });
    }

    /// Carries out an instruction, now or once the screen is shared.
    pub(super) fn instruct(&mut self, instruction: Instruction) {
        self.instruct_begun(instruction, None);
    }

    pub(super) fn repeat(&mut self) {
        match self.last.clone() {
            Some(last) => {
                // It may be in the text field since it failed.
                self.signal(Signal::Sent(last.text.clone()));
                self.write_history(LogKind::Asked, &last.text);
                self.instruct(Instruction { origin: last.origin.chosen_again(), ..last });
            }
            None => self.notify("There is nothing to repeat yet."),
        }
    }

    /// The same, with what began before the user had finished saying it.
    pub(super) fn instruct_begun(&mut self, instruction: Instruction, ahead: Option<Ahead>) {
        // What runs has nothing to do with what is watched, so it goes on.
        if self.is_about_watching(&instruction.text) {
            return;
        }
        self.spanish = looks_spanish(&instruction.text, self.spanish);
        if !self.stop_turn("New instruction") {
            // The answer to the one before may still be there.
            self.signal(Signal::Clear);
        }
        if self.hearing.is_held() {
            // Without what was said so far, the rest could mean something else.
            self.stop_listening();
        }
        self.hearing.forget();
        self.dismiss();
        self.view.page = None;
        if self.is_about_teaching(&instruction.text) || self.is_about_words(&instruction.text) {
            return;
        }
        // "Continue" and "go on, but use blue" mean nothing without the instruction before them.
        if !goes_on(&instruction.text) {
            self.last = Some(instruction.clone());
        }
        if !self.has_provider {
            self.put_back(&instruction);
            return self.fail("Finish connecting your model first.");
        }
        if !self.is_sharing() {
            return self.wait_for_screen(instruction);
        }
        self.log(ActivityKind::Instruction, &instruction.text);
        self.set_state(AssistantState::Thinking { label: "Understanding".into() });
        let id = self.next_attempt();
        let (stop, stopped) = oneshot::channel();
        let (engine, messages) = (self.engine.clone(), self.messages.clone());
        let ((settled, done), work) = (self.take_turns(), instruction.clone());
        let is_taught = self.is_teaching();
        tokio::spawn(async move {
            // The next turn begins once this is gone.
            let _done = done;
            tokio::pin!(stopped);
            let begun = async {
                match ahead {
                    Some(ahead) => ahead.finish(&work.text).await,
                    None => HeadStart::default(),
                }
            };
            let begun = tokio::select! {
                biased;
                _ = &mut stopped => None,
                begun = begun => Some(begun),
            };
            // The engine reports without saying for which turn, so the last one has to be over.
            settled.cancelled().await;
            let Some(begun) = begun else {
                let _ = messages.send(Message::Interrupted);
                return;
            };
            if !work.origin.is_spoken() {
                tokio::time::sleep(FOCUS_RETURN).await;
            }
            // Stopped during these waits, it must not begin.
            if !matches!(stopped.try_recv(), Err(TryRecvError::Empty)) {
                let _ = messages.send(Message::Interrupted);
                return;
            }
            let mut events = engine.subscribe();
            let turn = engine.submit_begun(&work.text, begun);
            tokio::pin!(turn);
            let result = loop {
                tokio::select! {
                    biased;
                    // First, so that a stop always finds the turn begun and can end it.
                    result = &mut turn => break result,
                    reason = &mut stopped => {
                        engine.interrupt(reason.unwrap_or("Stopped")).await;
                        let _ = messages.send(Message::Interrupted);
                        if is_taught {
                            // The lesson needs it before the turn that goes on with the step is over.
                            let _ = messages.send(Message::LeftOff(id, turn.await.deeds));
                        }
                        return;
                    }
                    Some(event) = events.recv() => {
                        let _ = messages.send(Message::Turn(id, event));
                    }
                }
            };
            while let Ok(event) = events.try_recv() {
                let _ = messages.send(Message::Turn(id, event));
            }
            let _ = messages.send(Message::TurnOver(id, result));
        });
        self.turn = Some(Running { id, instruction, stop, said: None, has_begun: false });
        self.look_for_unfinished();
    }

    /// Ends the turn, if there is one, and clears what it showed.
    pub(super) fn stop_turn(&mut self, reason: &'static str) -> bool {
        self.set_confirmation(None);
        let Some(turn) = self.turn.take() else { return false };
        self.learn_later(turn.id, &turn.instruction.text);
        // It may have ended by itself.
        let _ = turn.stop.send(reason);
        self.signal(Signal::Clear);
        true
    }

    pub(super) fn has_begun_turn(&self) -> bool {
        self.turn.as_ref().is_some_and(|turn| turn.has_begun)
    }

    /// Typed text that led nowhere is not lost.
    pub(super) fn put_back(&self, instruction: &Instruction) {
        if instruction.origin.is_spoken() {
            return;
        }
        let text = match &self.view.unfinished {
            // "Continue" says less than what it was to go on with.
            Some(unfinished) if adds_nothing(&instruction.text) => unfinished,
            _ => &instruction.text,
        };
        self.signal(Signal::Draft(text.clone()));
    }

    pub(super) fn turn_event(&mut self, id: u64, event: TurnEvent) {
        let Some(turn) = self.turn.as_mut().filter(|turn| turn.id == id) else { return };
        turn.has_begun = true;
        match event {
            TurnEvent::StateChanged(AssistantState::Idle) => self.rest(),
            TurnEvent::StateChanged(state) => {
                if !matches!(state, AssistantState::AwaitingConfirmation(_)) {
                    self.set_confirmation(None);
                }
                self.set_state(state);
            }
            TurnEvent::ConfirmationRequired(request) => {
                self.set_confirmation(Some(request));
                self.signal(Signal::Cue(Cue::Attention));
                self.open_question();
            }
            TurnEvent::ModelDecision(decision) => {
                let reply = decision.spoken_reply.trim();
                if !reply.is_empty() {
                    self.log(ActivityKind::Reply, reply);
                }
            }
            TurnEvent::ActionStarted { action, screen_point } => {
                let what = if action.reason.is_empty() { action.kind.as_str() } else { &action.reason };
                if let Some(at) = screen_point {
                    self.signal(Signal::Point { at, label: what.chars().take(MAX_LABEL_LENGTH).collect() });
                }
                self.log(ActivityKind::Action, what);
            }
            TurnEvent::ActionCompleted(outcome) => {
                if !outcome.succeeded {
                    self.signal(Signal::Clear);
                } else if matches!(outcome.kind, Kind::Click | Kind::RightClick | Kind::DoubleClick) {
                    self.signal(Signal::Clicked);
                    self.signal(Signal::Cue(Cue::Clicked));
                }
            }
            TurnEvent::AnnotationsUpdated { annotations, display, image_size } => {
                if !annotations.is_empty() {
                    self.signal(Signal::Cue(Cue::Drawing));
                }
                self.signal(Signal::Drawings { drawings: annotations, display, image_size });
            }
            TurnEvent::SpokenOutput(text) => {
                let text = text.trim();
                if !text.is_empty() && turn.said.as_deref() != Some(text) {
                    turn.said = Some(text.to_owned());
                    self.signal(Signal::Say(text.to_owned()));
                }
            }
            TurnEvent::StaleFrameDetected | TurnEvent::Interrupted => self.signal(Signal::Clear),
        }
    }

    /// What went wrong and why, and the page of the settings to look at.
    fn what_to_do(&self, fault: &Fault) -> String {
        let (problem, page) = match fault.source {
            Source::Model => {
                (format!("Couldn't get an answer from {}", self.engine.provider_capabilities().display_name), "Agent")
            }
            Source::Screen => ("Screen unavailable".into(), "Access"),
        };
        let place = fault.place.as_ref().map(|place| format!("{place} ")).unwrap_or_default();
        let reason = shorten(&fault.reason);
        format!("{place}{problem}: {}. Check Settings → {page}.", reason.trim_end_matches('.'))
    }

    pub(super) fn turn_over(&mut self, id: u64, result: TurnResult) {
        let Some(turn) = self.turn.take_if(|turn| turn.id == id) else {
            // It was over just before it was stopped.
            return self.learn_done(id, &result.deeds);
        };
        self.set_confirmation(None);
        self.learn(id, &turn.instruction.text, &result);
        self.look_for_unfinished();
        // After their own "no" the user knows.
        if result.can_retry {
            self.signal(Signal::Cue(Cue::Attention));
        }
        // The last watch may have ended during the turn.
        self.end_unused_sharing();
        let reply = result.reply.trim();
        match result.end {
            TurnEnd::Succeeded => {
                if turn.instruction.origin == Origin::Typed {
                    self.pick_up_addresses(&turn.instruction.text);
                }
                self.signal(Signal::Cue(Cue::Done));
                self.rest();
            }
            TurnEnd::Cancelled => {
                self.rest();
                if result.can_continue {
                    self.notify("Paused, because you took over. Say \"continue\" to go on.");
                    self.offer_to_continue();
                }
            }
            // The answer on the screen already says it.
            TurnEnd::Failed if turn.said.as_deref() == Some(reply) => self.rest(),
            TurnEnd::Failed => {
                self.put_back(&turn.instruction);
                match &result.fault {
                    Some(fault) => self.fail(&self.what_to_do(fault)),
                    None => self.fail(reply),
                }
                if result.can_continue {
                    self.offer_to_continue();
                }
                // Without a rest, the last instruction before a "continue" may be done already.
                if result.can_retry && (result.can_continue || !goes_on(&turn.instruction.text)) {
                    self.offer_to_retry();
                }
            }
        }
    }
}
