//! Carries out the actions of one decision, and tells how far that got.

use super::{EXPIRED_REPLY, Step, Stop, Turn, drawing, failed};
use crate::clock::monotonic_ms;
use crate::engine::early::{Ran, only_typed, typed_until};
use crate::engine::fence::millis;
use crate::engine::follow::{Next, Trail};
use crate::engine::perform::{Check, Lead, Performed};
use crate::engine::progress::shorten;
use crate::engine::repeats::Fingerprint;
use crate::engine::{join, proof};
use crate::key_chord::Modifier;
use crate::models::{
    ActionOutcome, ConfirmationSubject, DesktopAction, DesktopActionKind as Kind, Effect, ModelDecision, ScreenAnnotation,
    ScreenFrame, TurnEvent,
};
use crate::safety::RiskTier;
use std::collections::VecDeque;

/// A picture this soon after an action may not show yet what the action did.
const EFFECT_MS: f64 = 2_000.0;

/// What an action rests on.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Footing {
    /// The screen that the model saw.
    Seen,
    /// The one before was a stroke of the same drawing.
    Drawing,
    /// The one before left behind what this one needs, which was checked just now.
    Joined,
}

/// What a round's actions amounted to.
#[derive(Default)]
pub(super) struct Acted {
    pub did_something: bool,
    /// Something ran whose result has to be looked at.
    pub used_desktop: bool,
    /// The model asked for something already done.
    pub duplicate: bool,
    /// Every action ran, none of them on doubtful grounds.
    pub complete: bool,
    /// The actions that used the desktop.
    pub steps: Vec<proof::Step>,
}

impl Turn {
    /// Runs the decision's actions until one fails, changes what the next ones rely on, or the
    /// screen is no longer the one the model saw. `waiting_since` is set in a round that only waits.
    pub(super) async fn act(
        &mut self,
        decision: &ModelDecision,
        frame: &ScreenFrame,
        mut ran: VecDeque<Ran>,
        mut drawn: Vec<ScreenAnnotation>,
        waiting_since: Option<f64>,
    ) -> Step<Acted> {
        let mut acted = Acted::default();
        let mut last_kind = None;
        // The screen that the next action is judged on. For one that follows on another it is a new one.
        let (seen, mut frame) = (frame, frame.clone());
        let mut footing = Footing::Seen;
        let is_told = self.is_direct;
        // The next action, once a name in it has become a place.
        let mut found: Option<DesktopAction> = None;
        for (index, action) in decision.actions.iter().enumerate() {
            self.hand.live()?;
            if action.kind == Kind::Finish {
                break;
            }
            let mut action = found.take().unwrap_or_else(|| action.clone());
            if let Some(text) = action.text.as_mut().filter(|text| text.contains("\r\n")) {
                *text = text.replace("\r\n", "\n");
            }
            if let (Kind::Wait, Some(since)) = (action.kind, waiting_since) {
                let left_ms = self.wait_after_thinking(&action, seen);
                if left_ms <= 0 {
                    self.outcomes.push(ActionOutcome::success(&action, "Waited while you were thinking"));
                    acted.did_something = true;
                    continue;
                }
                let Some(fits_ms) = self.budget.take_wait(left_ms, since) else { return Ok(acted) };
                if fits_ms != action.wait_ms() {
                    action.duration_ms = Some(fits_ms);
                }
            }
            if ran.is_empty()
                && let Some(next) = decision.actions.get(index + 1)
                && let Some(both) = self.replace(&action, next, &frame, footing).await?
            {
                ran.extend(both);
            }
            let begun = ran.pop_front();
            if action.named.is_some() && action.start().is_none() {
                if let Some(ran) = &begun {
                    action = ran.action.clone();
                } else {
                    match self.hand.follow(Trail { seen, last: None, since_ms: monotonic_ms(), is_told }, &action).await? {
                        Next::Ready(ready) => (frame, action) = *ready,
                        Next::Unclear(reason, now) => {
                            self.outcomes.push(ActionOutcome::stale(&action, reason));
                            self.result = now;
                            return Ok(acted);
                        }
                    }
                }
            }
            let mut done_early = None;
            if let Some(Ran { on, performed, part, ended_ms, .. }) = begun {
                frame = on;
                match part {
                    Some(part) if performed.outcome.skipped_due_to_stale_frame => {
                        self.typed = Some(Beginning { text: part, on: frame.clone(), has_moved: false });
                        // The text is on the screen, whatever becomes of the rest.
                        self.last_action_ms = Some(ended_ms);
                        (acted.did_something, acted.used_desktop) = (true, true);
                        // The whole text is an action of its own.
                        self.hand.with_state(|state| {
                            self.hand.shared.step_ends(&mut state.progress, &performed.outcome);
                        })?;
                        match self.look_at_typed(&action).await? {
                            Some(now) => (frame, footing) = (now, Footing::Joined),
                            None => done_early = Some((performed, ended_ms)),
                        }
                    }
                    _ => done_early = Some((performed, ended_ms)),
                }
            }
            let fingerprint = Fingerprint::new(&action, &frame);
            let (performed, ended_ms) = match done_early {
                Some(done) => done,
                None => {
                    // An answer that presses a key several times means that.
                    let is_pressed_again = || {
                        let key = join::chord(&action);
                        key.is_some() && acted.steps.iter().any(|step| join::chord(&step.action) == key)
                    };
                    let is_meant = self.takes_small_steps || is_pressed_again();
                    if (!is_meant || join::activates(&action))
                        && let Some(objection) =
                            self.repeats.objection(&action, &fingerprint, &frame, self.hand.shared.config.max_hash_delta)
                    {
                        self.outcomes.push(ActionOutcome::failure(&action, objection));
                        acted.duplicate = true;
                        return Ok(acted);
                    }
                    if let Some(is_done) = self.act_alone(&action, &frame, &decision.status_label, &mut drawn).await? {
                        if !is_done {
                            return Ok(acted);
                        }
                        self.repeats.record(&action, fingerprint, &frame);
                        acted.did_something = true;
                        if action.kind == Kind::RunRoutine {
                            self.hand.shared.state().observer.screen_changed();
                            acted.used_desktop = true;
                            if self.defer_rest(&action, &decision.actions[index + 1..], None) {
                                return Ok(acted);
                            }
                        }
                        continue;
                    }
                    if action.kind == Kind::DrawPath && last_kind == Some(Kind::DrawPath) {
                        footing = Footing::Drawing;
                    }
                    let typed = match self.typed.as_ref().map_or(Ok(""), |typed| typed.of(&action, &frame)) {
                        Ok(typed) => typed.to_owned(),
                        Err(outcome) => {
                            self.outcomes.push(outcome);
                            return Ok(acted);
                        }
                    };
                    let last = acted.steps.last().map(|last| join::Step { action: &last.action, on: &last.on });
                    let watched_until_ms = last
                        .filter(|_| typed.is_empty())
                        .and_then(|last| self.hand.watched_until(last, self.ended_ms, &action, &frame));
                    let performed =
                        self.dispatch(&action, &typed, &frame, &decision.status_label, footing, watched_until_ms).await?;
                    if let Some(text) = performed.part.clone() {
                        self.typed = Some(Beginning { text, on: frame.clone(), has_moved: false });
                        self.last_action_ms = Some(monotonic_ms());
                        (acted.did_something, acted.used_desktop) = (true, true);
                    } else if !performed.outcome.skipped_due_to_stale_frame {
                        self.typed = self.typed.take().and_then(|before| before.after(&action, &frame, &typed));
                    }
                    (performed, monotonic_ms())
                }
            };
            self.ended_ms = ended_ms;
            self.hand.live()?;
            let begun_as = performed.outcome.action_id.clone();
            if !self.accept(performed)? {
                return Ok(acted);
            }
            self.hand.with_state(|state| state.steps.end(&begun_as, &action))?;
            if action.kind == Kind::Scroll {
                self.scrolled = Some((action.clone(), frame.clone()));
            }
            self.repeats.record(&action, fingerprint, &frame);
            self.hand.shared.state().observer.screen_changed();
            acted.did_something = true;
            acted.used_desktop = true;
            if action.kind != Kind::Wait {
                self.last_action_ms = Some(ended_ms);
            }
            last_kind = Some(action.kind);
            let tier = self.hand.judge(&action, &frame).tier;
            self.acted_on = Some(frame.clone());
            acted.steps.push(proof::Step { action: action.clone(), on: frame.clone(), tier });
            let rest = &decision.actions[index + 1..];
            if !ran.is_empty() {
                continue;
            }
            if rest.first().is_some_and(|next| is_told || join::can_follow(&action, next)) {
                let step = join::Step { action: &action, on: &frame };
                match self.hand.follow(Trail { seen, last: Some(step), since_ms: ended_ms, is_told }, &rest[0]).await? {
                    Next::Ready(ready) => {
                        let (now, next) = *ready;
                        (frame, found, footing) = (now, Some(next), Footing::Joined);
                    }
                    Next::Unclear(reason, now) => {
                        self.defer_rest(&action, rest, Some(&reason));
                        self.result = now;
                        return Ok(acted);
                    }
                }
            } else if self.defer_rest(&action, rest, None) {
                return Ok(acted);
            } else {
                footing = Footing::Seen;
            }
        }
        if let Some(Ran { on, performed, part, ended_ms, .. }) = ran.pop_front() {
            self.ended_ms = ended_ms;
            // The finished answer does not hold it, but it was done.
            self.typed = part.map(|text| Beginning { text, on, has_moved: false });
            self.last_action_ms = Some(ended_ms);
            self.accept(performed)?;
            (acted.did_something, acted.used_desktop) = (true, true);
            return Ok(acted);
        }
        if decision.is_cut {
            self.not_understood();
            return Ok(acted);
        }
        // A wait cut short by the budget proves nothing about what it waited for.
        acted.complete = !(waiting_since.is_some() && self.budget.has_cut_a_wait());
        Ok(acted)
    }

    /// Replaces all of a field with the text `next` after `select`, see [`Hand::replace`](crate::engine::hand::Hand).
    async fn replace(
        &mut self,
        select: &DesktopAction,
        next: &DesktopAction,
        frame: &ScreenFrame,
        footing: Footing,
    ) -> Step<Option<[Ran; 2]>> {
        if !self.hand.may_replace(select, frame) || next.kind != Kind::TypeText {
            return Ok(None);
        }
        let max_hash_delta = self.hand.shared.config.max_hash_delta;
        let is_repeated = |action| {
            let seen = Fingerprint::new(action, frame);
            self.repeats.objection(action, &seen, frame, max_hash_delta).is_some()
        };
        if is_repeated(select) || is_repeated(next) {
            return Ok(None);
        }
        self.hand.sleep(self.hand.user_quiet_left()).await?;
        // What is wrong shows again when they are typed.
        if footing == Footing::Seen && self.hand.shared.check_frame(frame, self.target.as_ref(), true, false).await.is_err() {
            return Ok(None);
        }
        let both = self.hand.replace(select, next, frame).await?;
        if both.is_some() {
            // The beginning of an earlier text is gone.
            (self.typed, self.target) = (None, None);
        }
        Ok(both)
    }

    /// How much of a wait is left. The application went on while the model was thinking about the picture.
    fn wait_after_thinking(&self, wait: &DesktopAction, seen: &ScreenFrame) -> i64 {
        let passed_ms = if self.awaits_effect(seen) { (monotonic_ms() - seen.monotonic_ms) as i64 } else { 0 };
        wait.wait_ms() - passed_ms
    }

    /// Does what needs no executor, and tells whether it worked. `None` for any other action.
    async fn act_alone(
        &mut self,
        action: &DesktopAction,
        frame: &ScreenFrame,
        status: &str,
        drawn: &mut Vec<ScreenAnnotation>,
    ) -> Step<Option<bool>> {
        let outcome = match action.kind {
            Kind::RunRoutine => self.run_routine(action, frame, status).await?,
            Kind::Watch => self.watch(action, frame, status)?,
            _ => {
                let drawing = self.draw(action, drawn, frame)?;
                let is_drawn = drawing.is_some();
                self.outcomes.extend(drawing);
                return Ok(is_drawn.then_some(true));
            }
        };
        let is_done = outcome.succeeded;
        self.record_outcome(outcome)?;
        Ok(Some(is_done))
    }

    /// Begins to watch for something. It goes on after this turn, whatever becomes of that.
    fn watch(&self, action: &DesktopAction, frame: &ScreenFrame, status: &str) -> Step<ActionOutcome> {
        self.hand.announce(action, frame, status)?;
        Ok(self.hand.shared.watch(action, self.instruction(), frame))
    }

    /// Handles the actions that only change the overlay.
    fn draw(
        &self,
        action: &DesktopAction,
        drawn: &mut Vec<ScreenAnnotation>,
        frame: &ScreenFrame,
    ) -> Step<Option<ActionOutcome>> {
        let detail = match (action.kind, &action.annotation) {
            (Kind::Annotate, Some(annotation)) => {
                drawn.push(annotation.clone());
                "Displayed annotation"
            }
            (Kind::ClearAnnotations, _) => {
                drawn.clear();
                "Cleared annotations"
            }
            _ => return Ok(None),
        };
        self.emit(drawing(drawn, frame))?;
        Ok(Some(ActionOutcome::success(action, detail)))
    }

    /// The screen as it is now, if the text whose beginning was typed can go on there with `action`.
    async fn look_at_typed(&self, action: &DesktopAction) -> Step<Option<ScreenFrame>> {
        let now = self.hand.shared.screen.fresh_frame().await.ok();
        self.hand.live()?;
        Ok(now.filter(|now| self.typed.as_ref().is_some_and(|typed| typed.goes_on(action, now))))
    }

    /// Checks one action against the screen, the safety rules and the user, then runs it. `typed` is the
    /// beginning of its text that is there already, and `watched_until_ms` is for [`Lead`].
    async fn dispatch(
        &mut self,
        action: &DesktopAction,
        typed: &str,
        frame: &ScreenFrame,
        status: &str,
        footing: Footing,
        watched_until_ms: Option<f64>,
    ) -> Step<Performed> {
        if action.kind != Kind::Wait {
            self.hand.sleep(self.hand.user_quiet_left()).await?;
        }
        let age_ms = monotonic_ms() - frame.monotonic_ms;
        if footing == Footing::Drawing {
            // The strokes before this one changed the picture, so only the window is compared.
            if let Ok(now) = self.hand.shared.screen.latest_frame().await {
                let (was, is) = (&frame.frontmost_app_id, &now.frontmost_app_id);
                if !was.is_empty() && !is.is_empty() && was != is {
                    self.hand.shared.state().emit(TurnEvent::StaleFrameDetected);
                    return Ok(ActionOutcome::stale(action, "Skipped stale stroke: frontmost app changed").into());
                }
            }
        } else if footing == Footing::Seen
            && action.kind.is_input()
            // A frame this young was taken for this very action, and there is another check after the
            // pointer's way.
            && !(action.kind.uses_coordinates() && age_ms < millis(self.hand.shared.config.max_first_frame_age))
            && let Err(stale) = self.hand.shared.check_frame(frame, self.target.as_ref(), !typed.is_empty(), false).await
        {
            let mut performed = Performed::stale(action, stale);
            if !typed.is_empty() {
                performed.outcome = only_typed(performed.outcome, typed);
            }
            return Ok(performed);
        }
        self.hand.live()?;

        let assessment = self.hand.assess(action, frame);
        let risky = assessment.tier == RiskTier::Consequential;
        let refused = |detail: String| {
            let so_far =
                if typed.is_empty() { String::new() } else { format!(". {}", typed_until(typed, "nothing more was allowed")) };
            ActionOutcome::failure(action, detail + &so_far)
        };
        if assessment.tier == RiskTier::Forbidden {
            let problem = format!("Blocked: {}", assessment.reason);
            self.hand.shared.log(action, frame, Some(&problem));
            self.record_outcome(refused(problem))?;
            return Err(Stop::Refused("Controlling this app is not allowed.".into()));
        }
        let allowed = if risky {
            let (action, target_app) = (action.clone(), frame.frontmost_app.clone());
            self.confirm(ConfirmationSubject::Action { action, risk_reason: assessment.reason, target_app }).await
        } else {
            Ok(true)
        };
        if !matches!(allowed, Ok(true)) {
            self.hand.shared.log(action, frame, Some("You did not allow it"));
        }
        if !allowed? {
            self.record_outcome(refused("Denied by user".into()))?;
            return Err(Stop::Refused("Action denied.".into()));
        }

        self.hand.announce(action, frame, status)?;
        let aims = action.kind.uses_coordinates() && footing != Footing::Drawing;
        // The pointer's way there and the user's answer take time, so the screen is checked again.
        let approach = aims && action.primary_point().is_some();
        let keeps_field = footing == Footing::Joined && !aims;
        let named = || action.named.as_ref().and_then(|_| join::control_at(frame, action)).cloned();
        // It was found for the first action only.
        let target = self.target.take().or_else(named);
        let check = match footing {
            Footing::Joined if aims && !risky => Check::IfOlder,
            _ if aims || risky => Check::Always,
            _ => Check::Never,
        };
        let lead = Lead { approach, check, target, keeps_field, approved: risky, watched_until_ms };
        if typed.is_empty() {
            return Ok(self.hand.shared.perform(action, frame, lead, &self.hand.cancel).await);
        }
        // The whole text was judged. What is left of it goes on where the beginning ends.
        let text = action.text.as_deref().and_then(|text| text.strip_prefix(typed)).map(str::to_owned);
        let rest = DesktopAction { text, ..action.clone() };
        let mut performed = self.hand.shared.perform(&rest, frame, lead, &self.hand.cancel).await;
        if performed.outcome.succeeded {
            performed.outcome.detail = self.hand.shared.typed(action);
        } else if performed.outcome.skipped_due_to_stale_frame {
            performed.outcome = only_typed(performed.outcome, typed);
        }
        Ok(performed)
    }

    /// Records what an action did. `false` means the model has to look again before anything else.
    fn accept(&mut self, performed: Performed) -> Step<bool> {
        let Performed { outcome, expired, .. } = performed;
        self.record_outcome(outcome.clone())?;
        if outcome.cancelled {
            return Err(Stop::Cancelled);
        }
        if expired {
            return failed(EXPIRED_REPLY);
        }
        match outcome.effect() {
            Effect::Done => return Ok(true),
            // The model may read the error and try another way.
            Effect::Nothing => return Ok(false),
            Effect::Unknown => {}
        }
        let reason = shorten(&outcome.detail);
        failed(format!("Could not complete the action: {}. Check window focus and permissions.", reason.trim_end_matches('.')))
    }

    /// After an action that can change the screen, input planned for the old screen has to wait for
    /// a new look. Strokes of one drawing go on without one.
    /// `objection` tells why the next one could not follow all the same.
    fn defer_rest(&mut self, action: &DesktopAction, rest: &[DesktopAction], objection: Option<&str>) -> bool {
        let draws_on = action.kind == Kind::DrawPath && rest.first().is_some_and(|next| next.kind == Kind::DrawPath);
        if draws_on || action.kind == Kind::SystemNotify {
            return false;
        }
        let depends = |kind: Kind| kind.is_input() || kind.opens() || matches!(kind, Kind::RunScript | Kind::RunRoutine);
        let before = self.outcomes.len();
        let because = objection.map(|reason| format!(": {reason}")).unwrap_or_default();
        self.outcomes.extend(rest.iter().filter(|next| depends(next.kind)).map(|next| {
            ActionOutcome::stale(next, format!("Deferred pending fresh observation after {}{because}", action.kind.as_str()))
        }));
        self.outcomes.len() > before
    }

    /// Whether this picture was taken so soon after the last action that its effect may be missing.
    fn awaits_effect(&self, seen: &ScreenFrame) -> bool {
        self.last_action_ms.is_some_and(|last| seen.monotonic_ms - last < EFFECT_MS)
    }
}

/// The beginning of a text that was typed without its end. It is kept until the end is there or it was
/// selected to be replaced, so that no text gets its beginning twice.
pub(super) struct Beginning {
    text: String,
    /// The screen that it was typed on.
    on: ScreenFrame,
    /// Something else was done since, so the cursor may no longer be at its end.
    has_moved: bool,
}

impl Beginning {
    fn is_in(&self, action: &DesktopAction) -> bool {
        action.kind == Kind::TypeText
            && !self.text.is_empty()
            && action.text.as_deref().is_some_and(|text| text.starts_with(&self.text))
    }

    /// Whether `action` can go on with it `now`, without a new look by the model.
    fn goes_on(&self, action: &DesktopAction, now: &ScreenFrame) -> bool {
        self.is_in(action) && join::lost_ground(&self.on, now).is_none() && join::keeps_field(&self.on, now)
    }

    /// How much of the text of `action` is in the field already that has the keyboard on `frame`. `Err`
    /// tells the model why the text cannot be typed.
    fn of(&self, action: &DesktopAction, frame: &ScreenFrame) -> Result<&str, ActionOutcome> {
        if !self.is_in(action) {
            return Ok("");
        }
        if !join::keeps_field(frame, frame) {
            let unknown = ActionOutcome::stale(action, "it is not certain which field has the keyboard now");
            return Err(only_typed(unknown, &self.text));
        }
        if !join::keeps_field(&self.on, frame) {
            return Ok("");
        }
        if self.has_moved {
            let count = self.text.chars().count();
            let detail = format!(
                "Nothing was typed: this field already got the first {count} characters of this text, and the cursor may have \
                 moved. Select all of the field with pressKey \"a\" and [\"{}\"], then type the whole text",
                Modifier::MAIN_NAME
            );
            return Err(ActionOutcome::stale(action, detail));
        }
        Ok(&self.text)
    }

    /// What is left of it after `action`, which found `typed` of its text there.
    pub(super) fn after(self, action: &DesktopAction, frame: &ScreenFrame, typed: &str) -> Option<Self> {
        let is_replaced = join::selects_all(action) && join::keeps_field(&self.on, frame);
        let has_moved = self.has_moved || !matches!(action.kind, Kind::Wait | Kind::Move) && !action.kind.scrolls();
        (typed.is_empty() && !is_replaced).then_some(Self { has_moved, ..self })
    }
}
