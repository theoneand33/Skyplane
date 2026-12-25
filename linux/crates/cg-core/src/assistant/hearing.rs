//! From the microphone to an instruction.

use super::cut_off::Beginning;
use super::hold::Hold;
use super::parts::Part;
use super::spoken::{self, Command};
use super::{Actor, AssistantState, Cue, Instruction, Message, Microphone, Page, Signal};
use crate::confirmation::{ConfirmationReply, classify};
use crate::engine::Ahead;
use crate::memory::LogKind;
use crate::ports::{Voice, VoiceError, VoiceEvent};
use crate::speech_cleanup::{clean, without_fillers};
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
    /// They outlast the microphone until all it heard has been read.
    pub(super) events: Option<mpsc::UnboundedReceiver<VoiceEvent>>,
    /// The attempt to start listening.
    pub(super) attempt: u64,
    pub(super) speech: Option<Speech>,
    /// While the talk key is held, and until what was said has been sent off.
    pub(super) hold: Option<Hold>,
    /// What begins before the user has finished. It is undone when this is dropped.
    pub(super) ahead: Option<Ahead>,
    /// What the user has said that is not carried out yet, as far as it is known.
    pub(super) words: String,
    /// A sentence that broke off, until the rest of it comes.
    pub(super) beginning: Option<Beginning>,
    /// Whether a turn was ended because the user began to speak, and it is not known yet what they said.
    pub(super) stopped_turn: bool,
}

/// One thing the user says. Its work is cancelled when it is dropped.
pub(super) struct Speech {
    id: u64,
    cancel: CancellationToken,
    _work: DropGuard,
    preview: Option<DropGuard>,
    /// The text of what may turn out to be the whole of it.
    candidate: Option<Candidate>,
    /// Whether the user has finished it.
    is_over: bool,
}

struct Candidate {
    samples: Arc<[f32]>,
    text: oneshot::Receiver<Transcript>,
    _work: DropGuard,
}

pub(super) struct Heard {
    pub(super) text: Transcript,
    /// When the user stopped speaking.
    pub(super) end_ms: f64,
    /// The confirmation that was pending then.
    pub(super) question: Option<String>,
}

impl Hearing {
    pub(super) async fn next(&mut self) -> Option<VoiceEvent> {
        match &mut self.events {
            Some(events) => Some(events.recv().await.unwrap_or(VoiceEvent::Lost)),
            None => None,
        }
    }

    /// Whether what is said is kept for the release of the talk key.
    pub(super) fn is_held(&self) -> bool {
        self.hold.as_ref().is_some_and(Hold::waits)
    }

    /// Leaves only what the user is still saying.
    pub(super) fn forget_finished_speech(&mut self) {
        if self.speech.take_if(|speech| speech.is_over).is_some() {
            self.ahead = None;
        }
    }

    fn current(&mut self, id: u64) -> Option<&mut Speech> {
        self.speech.as_mut().filter(|speech| speech.id == id)
    }
}

impl Speech {
    fn new(id: u64) -> Self {
        let cancel = CancellationToken::new();
        Self { id, _work: cancel.clone().drop_guard(), cancel, preview: None, candidate: None, is_over: false }
    }

    pub(super) fn id(&self) -> u64 {
        self.id
    }

    pub(super) fn is_over(&self) -> bool {
        self.is_over
    }
}

impl Candidate {
    /// Starts on the text at once, before it is sure that the user has finished. `on_text` hears of it unless
    /// they go on.
    fn new(
        voice: Arc<dyn Voice>,
        samples: Arc<[f32]>,
        speech: &CancellationToken,
        on_text: impl FnOnce(&str) + Send + 'static,
    ) -> Self {
        let (cancel, (sender, text)) = (speech.child_token(), oneshot::channel());
        let (_work, sound) = (cancel.clone().drop_guard(), samples.clone());
        tokio::spawn(async move {
            let transcript = voice.transcribe(sound, &cancel).await;
            if let (Ok(text), false) = (&transcript, cancel.is_cancelled()) {
                on_text(text);
            }
            sender.send(transcript)
        });
        Self { samples, text, _work }
    }
}

impl Actor {
    // The microphone

    pub(super) fn toggle_voice(&mut self) {
        match self.view.microphone {
            // Right after the last word this sends it off; in silence it stops.
            Microphone::On => self.finish_utterance(),
            Microphone::Starting => self.stop_talking(),
            Microphone::Off => self.listen(false),
        }
    }

    pub(super) fn finished(&mut self, attempt: u64, was_speaking: bool) {
        if attempt != self.hearing.attempt || self.view.microphone != Microphone::On {
            return;
        }
        if self.hearing.hold.as_ref().is_some_and(Hold::is_released) {
            // The events go on until everything it heard is there.
            self.close_microphone();
        } else if was_speaking {
            // It arrives as an utterance.
        } else if self.hears_the_rest() {
            self.take_rest();
        } else if !self.send_beginning() {
            self.stop_talking();
        }
    }

    /// `spares_question` leaves open what the user was asked, so that they can answer it.
    pub(super) fn listen(&mut self, spares_question: bool) {
        if !spares_question {
            self.stop_turn("New instruction");
            self.dismiss_notice();
        }
        if let Some(problem) = self.voice.problem() {
            return self.fail(&problem.0);
        }
        if self.may_leave_page() {
            self.view.page = None;
        }
        self.shares_to_watch = false;
        self.view.microphone = Microphone::Starting;
        if !spares_question {
            self.starting_microphone();
        }
        self.hearing.attempt = self.next_attempt();
        let (attempt, voice, messages) = (self.hearing.attempt, self.voice.clone(), self.messages.clone());
        tokio::spawn(async move { messages.send(Message::Listening(attempt, voice.listen().await)) });
        if self.view.remembers_sharing && self.has_provider {
            self.share();
        }
    }

    pub(super) fn starting_microphone(&mut self) {
        self.set_state(AssistantState::Thinking { label: "Starting microphone".into() });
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
                if self.view.state == AssistantState::Idle || (self.request.is_none() && self.turn.is_none()) {
                    self.rest();
                }
            }
            Err(error) => {
                self.view.microphone = Microphone::Off;
                self.hearing.hold = None;
                self.shares_to_watch = self.is_watching();
                if !self.shares_to_watch {
                    self.unshare("Stopped");
                }
                self.fail(&error.0);
                self.open_question();
            }
        }
    }

    pub(super) fn stop_listening(&mut self) {
        self.hearing.speech = None;
        self.hearing.hold = None;
        self.hearing.ahead = None;
        self.hearing.beginning = None;
        self.hearing.words.clear();
        self.hearing.stopped_turn = false;
        self.hearing.events = None;
        self.close_microphone();
    }

    /// What was said until now is still worked on.
    fn close_microphone(&mut self) {
        if self.view.microphone == Microphone::Off {
            return;
        }
        if self.view.microphone == Microphone::On {
            self.signal(Signal::Cue(Cue::ListeningStopped));
        }
        self.view.microphone = Microphone::Off;
        self.voice.stop_listening();
        self.engine.stop_observing();
        self.level.send_replace(0.0);
    }

    // Speech

    pub(super) fn hear(&mut self, event: VoiceEvent) {
        let is_closed = self.view.microphone == Microphone::Off;
        match event {
            VoiceEvent::Level(_) if is_closed => {}
            VoiceEvent::Lost if is_closed => self.all_heard(),
            VoiceEvent::Level(level) => {
                self.level.send_replace(if level < MIN_LEVEL { 0.0 } else { level });
            }
            VoiceEvent::Lost => {
                let words = std::mem::take(&mut self.hearing.words);
                self.write_down(words);
                self.stop_talking();
                self.fail("Microphone unavailable. Check your audio input.");
            }
            VoiceEvent::Speech(VadEvent::SpeechStarted) => self.speech_started(),
            VoiceEvent::Speech(VadEvent::Preview(_) | VadEvent::EndpointCandidate(_)) if !self.voice.takes_unfinished() => {}
            VoiceEvent::Speech(VadEvent::Preview(samples)) => self.preview(samples.into()),
            VoiceEvent::Speech(VadEvent::EndpointCandidate(samples)) => {
                if let Some(speech) = &mut self.hearing.speech {
                    // One text is made at a time, and this one is waited for.
                    speech.preview = None;
                    let (id, messages) = (speech.id, self.messages.clone());
                    let on_text = move |text: &str| {
                        let _ = messages.send(Message::Paused(id, text.to_owned()));
                    };
                    speech.candidate = Some(Candidate::new(self.voice.clone(), samples.into(), &speech.cancel, on_text));
                }
            }
            VoiceEvent::Speech(VadEvent::EndpointCandidateRevoked) => {
                if let Some(speech) = &mut self.hearing.speech {
                    speech.candidate = None;
                }
                if let Some(ahead) = &self.hearing.ahead {
                    ahead.go_on();
                }
            }
            VoiceEvent::Speech(VadEvent::UtteranceCompleted { samples, voice_end_ms }) => {
                trace::mark_at(Stage::SpeechEnded, voice_end_ms);
                self.transcribe(samples.into(), voice_end_ms);
            }
        }
    }

    fn speech_started(&mut self) {
        let speech = Speech::new(self.next_attempt());
        let before = self.hearing.speech.replace(speech);
        self.speak_ahead();
        if let Some(beginning) = &mut self.hearing.beginning {
            beginning.until = None;
            // Its text is still being made, and without it the sentence would have a gap.
            if let Some(speech) = before.filter(Speech::is_over) {
                beginning.rest.add(Part { speech, heard: None });
            }
        }
        self.engine.pause_observing_for_speech();
        // They may be answering the question, or asking to share the screen.
        if self.view.confirmation.is_some() || self.request.is_some() {
            return;
        }
        // One that has not reached the engine has nothing to go on with.
        self.hearing.stopped_turn |= self.has_begun_turn();
        self.stop_turn("New speech");
        self.dismiss_notice();
        self.signal(Signal::Clear);
        self.rest();
        self.show_words("");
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
        if !text.is_empty() {
            self.show_words(&text);
            self.hear_ahead(&text);
        }
    }

    pub(super) fn paused(&mut self, id: u64, text: &str) {
        // Once the utterance is over, its text comes in another way.
        if self.hearing.current(id).is_some_and(|speech| speech.candidate.is_some()) {
            self.pause_ahead(text);
        }
    }

    fn transcribe(&mut self, samples: Arc<[f32]>, end_ms: f64) {
        let Some(mut speech) = self.hearing.speech.take() else { return };
        let question = self.view.confirmation.as_ref().map(|confirmation| confirmation.request.id.clone());
        let id = speech.id;
        speech.preview = None;
        speech.is_over = true;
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
        if let Some(hold) = self.hearing.hold.as_mut().filter(|hold| hold.waits()) {
            return hold.parts.add(Part { speech, heard: None });
        }
        self.hearing.speech = Some(speech);
        self.transcribing();
    }

    /// A question stays while its answer is being worked on.
    pub(super) fn transcribing(&mut self) {
        if self.view.confirmation.is_none() {
            self.set_state(AssistantState::Thinking { label: "Transcribing".into() });
        }
    }

    pub(super) fn heard(&mut self, id: u64, heard: Heard) {
        let heard = match &mut self.hearing.hold {
            Some(hold) => match hold.parts.hear(id, heard) {
                Ok(()) => {
                    if self.hearing.speech.is_none() {
                        self.show_words("");
                        self.pause_ahead("");
                    }
                    return self.send_hold();
                }
                Err(heard) => heard,
            },
            None => heard,
        };
        let speech = self.hearing.speech.take_if(|speech| speech.id == id);
        match (&mut self.hearing.beginning, speech) {
            (Some(beginning), Some(speech)) => beginning.rest.add(Part { speech, heard: Some(heard) }),
            // One that is unknown was given up.
            (Some(beginning), None) => drop(beginning.rest.hear(id, heard)),
            (None, Some(_)) => {
                self.understand(heard);
                // The microphone may be off by now.
                return self.open_question();
            }
            (None, None) => return,
        }
        self.take_rest();
    }

    /// Does what the user said.
    pub(super) fn understand(&mut self, heard: Heard) {
        trace::mark(Stage::TranscriptReady);
        // Unless it is used for this instruction, what has begun is undone.
        let ahead = self.hearing.ahead.take();
        let stopped_turn = std::mem::take(&mut self.hearing.stopped_turn);
        let words = std::mem::take(&mut self.hearing.words);
        let asked = self.view.confirmation.is_some();
        let said = match &heard.text {
            Ok(said) => said,
            // The question stays, and shows this below it.
            Err(error) if asked => return self.report(&error.0),
            Err(error) => {
                // Half an instruction can mean something else, so it is not carried out alone.
                self.write_down(words);
                self.hearing.beginning = None;
                self.fail(&error.0);
                if stopped_turn {
                    self.offer_to_continue();
                }
                return;
            }
        };
        let text = without_fillers(said);
        // A cough, a click or an "um".
        if !text.contains(char::is_alphanumeric) {
            if asked {
                // A "hmm" is no answer, so they are asked again.
                self.answered(said);
                return;
            }
            self.rest();
            if self.hearing.beginning.is_some() {
                self.hearing.ahead = ahead;
                self.wait_for_rest();
            } else if stopped_turn {
                self.notify("Paused by a sound without words. Say \"continue\" to go on.");
                self.offer_to_continue();
            }
            return;
        }
        self.write_history(LogKind::Heard, said);
        // An answer is judged with everything the user said: after an "uh", a "yes" is not certain.
        let text = if asked { said.clone() } else { text };
        if should_stop_voice(&text) {
            return self.stop_talking();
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
        let beginning = self.hearing.beginning.take();
        match command {
            Some(Command::ShareScreen) => return self.share(),
            Some(Command::StopSharing) if self.is_sharing() => return self.stop_sharing(),
            Some(Command::StopSharing | Command::Cancel) => {
                self.stop_turn("Canceled by voice");
                self.rest();
                if self.request.is_some() {
                    self.dismiss_notice();
                    let listening = self.view.microphone == Microphone::On;
                    self.notify(if listening { "Canceled. Still listening." } else { "Canceled." });
                }
                return;
            }
            Some(Command::Type) => {
                self.stop_talking();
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
        let text = clean(&beginning.map_or(text.clone(), |beginning| beginning.with(&text)));
        if self.is_about_watching(&text) {
            // Speech stops a turn before anyone knows what it is about.
            if stopped_turn {
                self.offer_to_continue();
            }
            return;
        }
        if let Err(ahead) = self.keep_beginning(&text, heard.end_ms, ahead) {
            self.take_spoken(text, heard.end_ms, ahead);
        }
    }

    /// Carries out what the user said, or lets them correct it first.
    pub(super) fn take_spoken(&mut self, text: String, end_ms: f64, ahead: Option<Ahead>) {
        if !self.view.reviews_speech {
            return self.instruct_begun(Instruction { text, spoken_ms: Some(end_ms), is_typed: false }, ahead);
        }
        // It takes the place of whatever is going on, as it would when it is carried out.
        self.stop_turn("New instruction");
        self.dismiss_notice();
        // Nothing may be added while they write.
        self.stop_listening();
        self.rest();
        self.signal(Signal::Heard(text));
        self.view.page = Some(Page::Composer);
    }
}
