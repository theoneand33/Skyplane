//! Sharing the screen, and instructions that wait for it.

use super::{Actor, AssistantState, Instruction, Message, Microphone, Page, REQUEST, SharingState, Signal};
use crate::engine::adds_nothing;
use crate::ports::{SharingError, SharingEvent};
use tokio::task::JoinHandle;
use tokio::time::Instant;

/// An attempt to share, or the sharing it led to.
pub(super) struct Session {
    attempt: u64,
    task: JoinHandle<()>,
}

impl Actor {
    pub(super) fn is_sharing(&self) -> bool {
        self.view.sharing == SharingState::On
    }

    /// Asks the desktop, which asks the user if it has to.
    pub(super) fn share(&mut self) {
        match self.view.sharing {
            SharingState::Asking => return,
            SharingState::On => return self.resume_request(),
            SharingState::Off => {}
        }
        self.view.sharing = SharingState::Asking;
        // The desktop's question may take the user longer than the notice lasts.
        self.view.notice = None;
        self.expiry = None;
        if self.request.is_some() {
            self.set_state(AssistantState::Thinking { label: "Waiting for permission".into() });
        }
        let attempt = self.next_attempt();
        let (desktop, messages, settled) = (self.desktop.clone(), self.messages.clone(), self.settled.clone());
        let task = tokio::spawn(async move {
            settled.cancelled().await;
            let result = desktop.start().await;
            let shared = result.is_ok();
            let mut listens = messages.send(Message::Shared(attempt, result)).is_ok();
            while shared && listens {
                let event = desktop.event().await;
                listens = messages.send(Message::Sharing(attempt, event)).is_ok() && event != SharingEvent::Ended;
            }
        });
        self.session = Some(Session { attempt, task });
    }

    fn is_current(&self, attempt: u64) -> bool {
        self.session.as_ref().is_some_and(|session| session.attempt == attempt)
    }

    pub(super) fn shared(&mut self, attempt: u64, result: Result<(), SharingError>) {
        if !self.is_current(attempt) {
            return;
        }
        match result {
            Ok(()) => {
                self.view.sharing = SharingState::On;
                self.observe();
                self.resume_request();
            }
            Err(error) => {
                self.view.sharing = SharingState::Off;
                self.session = None;
                self.fail(&error.0);
                self.put_back_request();
            }
        }
    }

    pub(super) fn sharing_event(&mut self, attempt: u64, event: SharingEvent) {
        if !self.is_current(attempt) {
            return;
        }
        match event {
            SharingEvent::UserTookOver => {
                let engine = self.engine.clone();
                tokio::spawn(async move { engine.notify_user_input(false).await });
            }
            SharingEvent::Ended => self.stop_sharing(),
        }
    }

    pub(super) fn stop_sharing(&mut self) {
        self.hearing.beginning = None;
        let was_watching = self.is_watching();
        self.unshare("Screen sharing stopped");
        let listening = self.view.microphone == Microphone::On;
        self.notify(match (was_watching, listening) {
            (true, _) => "Sharing stopped, so nothing is watched any more.",
            (false, true) => "Sharing stopped. Still listening.",
            (false, false) => "Screen sharing stopped.",
        });
    }

    /// Ends sharing, and the turn, which cannot go on without it.
    pub(super) fn unshare(&mut self, reason: &'static str) {
        self.dismiss_notice();
        let Some(session) = self.session.take() else { return };
        self.engine.stop_watching(|_| true);
        self.shares_to_watch = false;
        self.hearing.ahead = None;
        self.view.sharing = SharingState::Off;
        self.engine.lose_sight();
        self.stop_turn(reason);
        self.rest();
        let (desktop, (settled, done)) = (self.desktop.clone(), self.take_turns());
        tokio::spawn(async move {
            let _done = done;
            // Keys can only be released while the desktop still takes input.
            settled.cancelled().await;
            session.task.abort();
            let _ = session.task.await;
            desktop.stop().await;
        });
    }

    /// Background looks at the screen, only while the user talks to Skyplane.
    pub(super) fn observe(&self) {
        if self.is_sharing() && self.view.microphone == Microphone::On && self.has_provider {
            self.engine.start_observing();
        }
    }

    /// Keeps an instruction until the screen is shared.
    pub(super) fn wait_for_screen(&mut self, instruction: Instruction) {
        if self.view.remembers_sharing || self.view.sharing == SharingState::Asking {
            self.request = Some(instruction);
            self.set_state(AssistantState::Thinking { label: "Waiting for permission".into() });
            return self.share();
        }
        self.request = Some(instruction);
        self.put_back_request();
        self.rest();
        self.remind_of_request();
    }

    /// Puts what waits into the text field, where the user can change it before they share the screen. Not a
    /// bare "continue": sharing sends what is in the field, and what it goes on with would start all over.
    fn put_back_request(&self) {
        if let Some(request) = self.request.as_ref().filter(|request| !adds_nothing(&request.text)) {
            self.put_back(request);
        }
    }

    pub(super) fn remind_of_request(&mut self) {
        self.notify("Click to review screen sharing.");
        self.expiry = Some(Instant::now() + REQUEST);
    }

    /// Starts what waited for the screen, unless the user is saying what may replace it.
    pub(super) fn start_request(&mut self) {
        if self.request.is_some() && self.is_sharing() && !self.hearing.is_held() {
            self.resume_request();
        }
    }

    fn resume_request(&mut self) {
        if self.request.is_some() && self.hearing.is_held() {
            self.view.notice = None;
            self.expiry = None;
            if self.view.microphone == Microphone::On {
                self.rest();
                self.show_words("");
            }
            return;
        }
        let request = self.request.take();
        self.dismiss_notice();
        match request {
            Some(instruction) => {
                if instruction.spoken_ms.is_none() {
                    self.signal(Signal::Sent(instruction.text.clone()));
                }
                self.instruct(instruction);
            }
            None => {
                if self.view.page == Some(Page::Composer) {
                    self.view.page = None;
                }
                if self.turn.is_none() && self.view.confirmation.is_none() {
                    self.rest();
                }
            }
        }
    }

    pub(super) fn forget_request(&mut self) {
        if self.request.is_some() {
            self.dismiss_notice();
            if self.turn.is_none() {
                self.rest();
            }
        }
    }
}
