//! Looks at the screen in the background and keeps the last observation, in memory only, as
//! context for the next turn. It never acts, speaks or remembers anything.

use super::fence::millis;
use super::{Shared, State, TurnEngine};
use crate::clock::monotonic_ms;
use crate::live_observation::{self, FrameSignature, Observation};
use crate::models::{ModelDecision, ScreenFrame};
use crate::ports::ProviderError;
use std::sync::Arc;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

#[derive(Default)]
pub(super) struct Observer {
    session: Option<CancellationToken>,
    /// The question that the model is answering in the background, for the observer or for a watch.
    request: Option<CancellationToken>,
    latest: Option<Observation>,
    last_seen: Option<FrameSignature>,
    last_request_ms: Option<f64>,
    /// Set by speech and by failures.
    quiet_until_ms: f64,
    failures: u32,
}

impl Observer {
    pub(super) fn stop(&mut self) {
        self.cancel_request();
        if let Some(session) = std::mem::take(self).session {
            session.cancel();
        }
    }

    pub(super) fn cancel_request(&mut self) {
        if let Some(request) = self.request.take() {
            request.cancel();
        }
    }

    /// Whether the model may be asked something in the background now. It gets one such question at a time.
    pub(super) fn is_free(&self) -> bool {
        monotonic_ms() >= self.quiet_until_ms && self.request.as_ref().is_none_or(CancellationToken::is_cancelled)
    }

    /// The token for a question that also ends with `parent`. `None` if the model is not free.
    pub(super) fn begin_request(&mut self, parent: &CancellationToken) -> Option<CancellationToken> {
        self.is_free().then(|| self.request.insert(parent.child_token()).clone())
    }

    /// For a question that was answered. One that was cancelled has made way for another already.
    pub(super) fn end_request(&mut self) {
        self.request = None;
    }

    /// Leaves the provider alone for a while.
    pub(super) fn pause(&mut self, pause: Duration) {
        self.cancel_request();
        self.quiet_until_ms = self.quiet_until_ms.max(monotonic_ms() + millis(pause));
    }

    /// Forgets what the screen looked like, because an action changed it.
    pub(super) fn screen_changed(&mut self) {
        self.latest = None;
        self.last_seen = None;
    }
}

impl TurnEngine {
    /// Starts background looks, if the provider is allowed to observe.
    pub fn start_observing(&self) {
        let mut state = self.0.state();
        if !live_observation::may_observe(&state.provider.capabilities()) {
            state.observer.stop();
        } else if state.observer.session.is_none() {
            let session = CancellationToken::new();
            state.observer.session = Some(session.clone());
            tokio::spawn(observe(self.0.clone(), session));
        }
    }

    /// Stops background looks and forgets the last observation.
    pub fn stop_observing(&self) {
        self.0.state().observer.stop();
    }

    /// The screen is no longer shared. What the user does from now on is not noticed.
    pub fn lose_sight(&self) {
        let mut state = self.0.state();
        state.observer.stop();
        state.steps.user_acted();
    }

    /// Frees the provider for the instruction the user has started to speak.
    pub fn pause_observing_for_speech(&self) {
        self.0.state().observer.pause(self.0.config.observation.speech_pause);
    }
}

async fn observe(shared: Arc<Shared>, session: CancellationToken) {
    while !session.is_cancelled() {
        shared.look(&session).await;
        let _ = session.run_until_cancelled(tokio::time::sleep(shared.config.observation.poll)).await;
    }
}

impl Shared {
    fn may_look(&self, state: &State, session: &CancellationToken) -> bool {
        let observer = &state.observer;
        !session.is_cancelled()
            && state.may_ask_in_background()
            && observer.last_request_ms.is_none_or(|last| monotonic_ms() - last >= millis(self.config.observation.min_interval))
    }

    async fn look(&self, session: &CancellationToken) {
        if !self.may_look(&self.state(), session) {
            return;
        }
        let Ok(frame) = self.screen.latest_frame().await else { return };
        if frame.jpeg.is_empty() || live_observation::is_private(&frame) {
            return;
        }
        let signature = FrameSignature::from(&frame);
        let (provider, context, request) = {
            let mut state = self.state();
            let last_seen = state.observer.last_seen.as_ref();
            let news = last_seen.is_none_or(|last| signature.differs_from(last, self.config.observation.min_hash_delta));
            if !news || !self.may_look(&state, session) {
                return;
            }
            let context = live_observation::context(&frame, last_seen.is_some_and(|last| !last.is_on(&frame.display)));
            let Some(request) = state.observer.begin_request(session) else { return };
            state.observer.last_request_ms = Some(monotonic_ms());
            (state.provider.clone(), context, request)
        };
        let answer = provider.decide(&context, &|_| {}, &request).await;
        let mut state = self.state();
        if !request.is_cancelled() {
            state.observer.end_request();
            self.keep(&mut state, &frame, signature, answer);
        }
    }

    fn keep(
        &self,
        state: &mut State,
        frame: &ScreenFrame,
        signature: FrameSignature,
        answer: Result<ModelDecision, ProviderError>,
    ) {
        let Ok(decision) = answer else {
            let backoff = self.config.observation.backoff(state.observer.failures);
            state.observer.failures += 1;
            state.observer.quiet_until_ms = monotonic_ms() + millis(backoff);
            return;
        };
        state.count_usage(decision.usage);
        state.observer.failures = 0;
        state.observer.last_seen = Some(signature);
        if let Some(summary) = live_observation::safe_summary(&decision) {
            state.observer.latest = Some(Observation {
                summary,
                app: frame.frontmost_app.clone(),
                window_title: frame.window_title.clone(),
                display: frame.display.clone(),
                frame_ms: frame.monotonic_ms,
            });
        }
    }

    /// The last observation as context for a turn that starts on `frame`, if it still applies.
    pub(super) fn observed_context(&self, frame: &ScreenFrame) -> Option<String> {
        let state = self.state();
        let latest = state.observer.latest.as_ref()?;
        let age_ms = monotonic_ms() - latest.frame_ms;
        (age_ms < millis(self.config.observation.max_age)
            && latest.display == frame.display
            && !live_observation::is_private(frame))
        .then(|| live_observation::render(latest, age_ms))
    }
}
