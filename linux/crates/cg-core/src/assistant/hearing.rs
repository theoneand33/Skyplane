//! From the microphone to an instruction.

use super::spoken::{self, Command};
use super::{Actor, AssistantState, Cue, Instruction, Message, Microphone, Page, Signal};
use crate::confirmation::{ConfirmationReply, classify};
use crate::ports::{Voice, VoiceError, VoiceEvent};
use crate::trace::{self, Stage};
use crate::vad::VadEvent;
use crate::voice_sleep::should_stop_voice;
use std::sync::Arc;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::{CancellationToken, DropGuard};

/// Quieter sound does not move the level display.
const MIN_LEVEL: f32 = 0.03;

type Transcript = Result<String, VoiceError>;

/// What the microphone reports, and the work on what is being said.
#[derive(Default)]
pub(super) struct Hearing {
    events: Option<mpsc::UnboundedReceiver<VoiceEvent>>,
    /// The attempt to start listening.
    attempt: u64,
    speech: Option<Speech>,
}

/// One thing the user says. Its work is cancelled when it is dropped.
struct Speech {
    id: u64,
    cancel: CancellationToken,
    _work: DropGuard,
    preview: Option<DropGuard>,
    /// The text of what may turn out to be the whole of it.
    candidate: Option<Candidate>,
}

struct Candidate {
    samples: Arc<[f32]>,
    text: oneshot::Receiver<Transcript>,
    _work: DropGuard,
}

pub(super) struct Heard {
    text: Transcript,
    /// When the user stopped speaking.
    end_ms: f64,
    /// The confirmation that was pending then.
    question: Option<String>,
}

impl Hearing {
    pub(super) async fn next(&mut self) -> Option<VoiceEvent> {
        match &mut self.events {
            Some(events) => Some(events.recv().await.unwrap_or(VoiceEvent::Lost)),
            None => None,
        }
    }

    pub(super) fn forget_speech(&mut self) {
        self.speech = None;
    }

    fn current(&mut self, id: u64) -> Option<&mut Speech> {
        self.speech.as_mut().filter(|speech| speech.id == id)
    }
}

impl Speech {
    fn new(id: u64) -> Self {
        let cancel = CancellationToken::new();
        Self { id, _work: cancel.clone().drop_guard(), cancel, preview: None, candidate: None }
    }
}

impl Candidate {
    /// Starts on the text at once, before it is sure that the user has finished.
    fn new(voice: Arc<dyn Voice>, samples: Arc<[f32]>, speech: &CancellationToken) -> Self {
        let (cancel, (sender, text)) = (speech.child_token(), oneshot::channel());
        let (_work, sound) = (cancel.clone().drop_guard(), samples.clone());
        tokio::spawn(async move { sender.send(voice.transcribe(sound, &cancel).await) });
        Self { samples, text, _work }
    }
}

impl Actor {
    // The microphone

    pub(super) fn toggle_voice(&mut self) {
        match self.view.microphone {
            Microphone::On => {
                // Right after the last word this sends it off; in silence it stops.
                let (attempt, voice, messages) = (self.hearing.attempt, self.voice.clone(), self.messages.clone());
                tokio::spawn(async move { messages.send(Message::Finished(attempt, voice.finish_utterance().await)) });
            }
            Microphone::Starting => self.stop(),
            Microphone::Off => self.listen(),
        }
    }

    pub(super) fn finished(&mut self, attempt: u64, was_speaking: bool) {
        if !was_speaking && attempt == self.hearing.attempt && self.view.microphone == Microphone::On {
            self.stop();
        }
    }

    fn listen(&mut self) {
        self.stop_turn("New instruction");
        self.dismiss_notice();
        if let Some(problem) = self.voice.problem() {
            return self.fail(&problem.0);
        }
        if self.may_leave_page() {
            self.view.page = None;
        }
        self.view.microphone = Microphone::Starting;
        self.set_state(AssistantState::Thinking { label: "Starting microphone".into() });
        self.hearing.attempt = self.next_attempt();
        let (attempt, voice, messages) = (self.hearing.attempt, self.voice.clone(), self.messages.clone());
        tokio::spawn(async move { messages.send(Message::Listening(attempt, voice.listen().await)) });
        if self.view.remembers_sharing && self.has_provider {
            self.share();
        }
    }

    pub(super) fn listening(&mut self, attempt: u64, result: Result<mpsc::UnboundedReceiver<VoiceEvent>, VoiceError>) {
        if attempt != self.hearing.attempt || self.view.microphone != Microphone::Starting {
            if result.is_ok() && self.view.microphone == Microphone::Off {
                self.voice.stop_listening();
            }
            return;
        }
        match result {
            Ok(events) => {
                self.hearing.events = Some(events);
                self.view.microphone = Microphone::On;
                // The voice may have turned out to work only now.
                if self.view.page == Some(Page::Welcome) {
                    self.view.page = None;
                }
                self.signal(Signal::Cue(Cue::ListeningStarted));
                self.observe();
                if self.request.is_none() && self.turn.is_none() {
                    self.rest();
                }
            }
            Err(error) => {
                self.view.microphone = Microphone::Off;
                self.unshare("Stopped");
                self.fail(&error.0);
            }
        }
    }

    pub(super) fn stop_listening(&mut self) {
        self.hearing.forget_speech();
        if self.view.microphone == Microphone::Off {
            return;
        }
        if self.view.microphone == Microphone::On {
            self.signal(Signal::Cue(Cue::ListeningStopped));
        }
        self.view.microphone = Microphone::Off;
        self.hearing.events = None;
        self.voice.stop_listening();
        self.level.send_replace(0.0);
    }

    // Speech

    pub(super) fn hear(&mut self, event: VoiceEvent) {
        match event {
            VoiceEvent::Level(level) => {
                self.level.send_replace(if level < MIN_LEVEL { 0.0 } else { level });
            }
            VoiceEvent::Lost => {
                self.stop();
                self.fail("Microphone unavailable. Check your audio input.");
            }
            VoiceEvent::Speech(VadEvent::SpeechStarted) => self.speech_started(),
            VoiceEvent::Speech(VadEvent::Preview(_) | VadEvent::EndpointCandidate(_)) if !self.voice.takes_unfinished() => {}
            VoiceEvent::Speech(VadEvent::Preview(samples)) => self.preview(samples.into()),
            VoiceEvent::Speech(VadEvent::EndpointCandidate(samples)) => {
                if let Some(speech) = &mut self.hearing.speech {
                    // One text is made at a time, and this one is waited for.
                    speech.preview = None;
                    speech.candidate = Some(Candidate::new(self.voice.clone(), samples.into(), &speech.cancel));
                }
            }
            VoiceEvent::Speech(VadEvent::EndpointCandidateRevoked) => {
                if let Some(speech) = &mut self.hearing.speech {
                    speech.candidate = None;
                }
            }
            VoiceEvent::Speech(VadEvent::UtteranceCompleted { samples, voice_end_ms }) => {
                trace::mark_at(Stage::SpeechEnded, voice_end_ms);
                self.transcribe(samples.into(), voice_end_ms);
            }
        }
    }

    fn speech_started(&mut self) {
        self.hearing.speech = Some(Speech::new(self.next_attempt()));
        self.engine.pause_observing_for_speech();
        // They may be answering the question, or asking to share the screen.
        if self.view.confirmation.is_some() || self.request.is_some() {
            return;
        }
        self.stop_turn("New speech");
        self.dismiss_notice();
        self.signal(Signal::Clear);
        self.rest();
    }

    /// Shows what was said so far. One at a time: the next one covers more anyway.
    fn preview(&mut self, samples: Arc<[f32]>) {
        let Some(speech) = self.hearing.speech.as_mut().filter(|speech| speech.preview.is_none()) else { return };
        let (id, cancel) = (speech.id, speech.cancel.child_token());
        speech.preview = Some(cancel.clone().drop_guard());
        let (voice, messages) = (self.voice.clone(), self.messages.clone());
        tokio::spawn(async move {
            let text = voice.transcribe(samples, &cancel).await.unwrap_or_default();
            // A cancelled one has nothing to say, and another may have taken its place.
            if !cancel.is_cancelled() {
                let _ = messages.send(Message::Previewed(id, text));
            }
        });
    }

    pub(super) fn previewed(&mut self, id: u64, text: String) {
        let Some(speech) = self.hearing.current(id) else { return };
        speech.preview = None;
        // In any other state the whole of it is already being worked on.
        if !text.is_empty()
            && let AssistantState::Listening { partial_transcript } = &mut self.view.state
        {
            *partial_transcript = text;
        }
    }

    fn transcribe(&mut self, samples: Arc<[f32]>, end_ms: f64) {
        let Some(speech) = &mut self.hearing.speech else { return };
        let question = self.view.confirmation.as_ref().map(|confirmation| confirmation.request.id.clone());
        let asked = question.is_some();
        let id = speech.id;
        speech.preview = None;
        let early = speech.candidate.take().filter(|candidate| candidate.samples == samples);
        let (cancel, voice, messages) = (speech.cancel.clone(), self.voice.clone(), self.messages.clone());
        tokio::spawn(async move {
            let early = match early {
                Some(mut candidate) => (&mut candidate.text).await.ok().and_then(Result::ok),
                None => None,
            };
            let text = match early {
                Some(text) => Ok(text),
                None => voice.transcribe(samples, &cancel).await,
            };
            messages.send(Message::Heard(id, Heard { text, end_ms, question }))
        });
        if !asked {
            self.set_state(AssistantState::Thinking { label: "Transcribing".into() });
        }
    }

    pub(super) fn heard(&mut self, id: u64, heard: Heard) {
        if self.hearing.current(id).is_none() {
            return;
        }
        trace::mark(Stage::TranscriptReady);
        self.hearing.forget_speech();
        let asked = self.view.confirmation.is_some();
        let text = match heard.text {
            Ok(text) => text,
            // The question stays, and shows this below it.
            Err(error) if asked => return self.report(&error.0),
            Err(error) => return self.fail(&error.0),
        };
        // A cough or a click.
        if !text.contains(char::is_alphanumeric) {
            if !asked {
                self.rest();
            }
            return;
        }
        if should_stop_voice(&text) {
            return self.stop();
        }
        let command = spoken::command(&text);
        if let Some(confirmation) = &self.view.confirmation {
            // A "yes" to a question that came up while they were speaking is no answer to it.
            let answers_this = heard.question.as_deref() == Some(&confirmation.request.id);
            if command == Some(Command::StopSharing) {
                return self.stop_sharing();
            }
            if !answers_this && classify(&text, Some(&confirmation.request)) == ConfirmationReply::Approve {
                return;
            }
            if self.answered(&text) || command == Some(Command::ShareScreen) {
                return;
            }
        }
        match command {
            Some(Command::ShareScreen) => return self.share(),
            Some(Command::StopSharing) if self.is_sharing() => return self.stop_sharing(),
            Some(Command::StopSharing | Command::Cancel) => {
                self.stop_turn("Canceled by voice");
                self.rest();
                if self.request.is_some() {
                    self.dismiss_notice();
                    self.notify("Canceled. Still listening.");
                }
                return;
            }
            Some(Command::Type) => {
                self.stop();
                self.view.page = Some(Page::Composer);
                return;
            }
            None => {}
        }
        // Sharing the screen takes more than a "yes".
        if self.request.is_some() && classify(&text, None) == ConfirmationReply::Approve {
            self.rest();
            return self.remind_of_request();
        }
        self.instruct(Instruction { text, spoken_ms: Some(heard.end_ms) });
    }
}
