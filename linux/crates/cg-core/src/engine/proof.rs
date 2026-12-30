//! Whether the screen itself shows that the last actions of a request did what they were meant to, so that
//! the model does not have to look once more only to say so.
//!
//! The model says which answer is the last one. That something changed proves nothing, since an error message
//! is a change too. So only what can be read off counts: a text is the content of a field, and what was
//! clicked is now on instead of off, or the other way round, or closed the menu or dialog that the same answer
//! had opened. For anything else the model can say beforehand which words will come up, such as the title of the
//! page that a link leads to. Without them the model looks again.

use super::fence::{is_unchanged, millis, same_window};
use super::{EngineConfig, join};
use crate::clock::monotonic_ms;
use crate::models::{DesktopAction, DesktopActionKind as Kind, ScreenFrame};
use crate::safety::RiskTier;
use crate::text::{contains_phrase, fold_words};
use std::time::Duration;

/// How long the words that the model foretold may take to come up.
const LIMIT: Duration = Duration::from_millis(2_000);
/// How long the screen stays as it is once something else came up instead.
const ELSEWHERE_MS: f64 = 500.0;

/// An action that ran and reported success.
pub(super) struct Step {
    pub action: DesktopAction,
    /// The screen it was judged on.
    pub on: ScreenFrame,
    pub tier: RiskTier,
}

/// What the last answer of a request was meant to reach.
#[derive(Clone, Copy)]
pub(super) struct Goal<'a> {
    pub steps: &'a [Step],
    /// The words that the model expects to come up.
    pub shows: Option<&'a str>,
    /// The application that the last step was to bring to the front. Then nothing else counts.
    pub front: Option<&'a str>,
}

/// What shows that a goal is reached.
#[derive(PartialEq)]
enum Evidence {
    Effect,
    /// A dialog closed. An error message can still follow, such as after "Save".
    DialogClosed,
}

impl Goal<'_> {
    /// Whether all steps show their effect, the last one on the screen `now`.
    pub fn is_reached(&self, now: &ScreenFrame) -> bool {
        self.evidence(now).is_some()
    }

    fn evidence(&self, now: &ScreenFrame) -> Option<Evidence> {
        let (first, last) = self.steps.first().zip(self.steps.last())?;
        if let Some(front) = self.front {
            return is_in_front(front, last, now).then_some(Evidence::Effect);
        }
        let after = self.steps.iter().skip(1).map(|next| (Some(&next.action), &next.on));
        let came_up = |words| last.tier.needs_no_answer() && came_up(words, &last.on, now);
        if !self.steps.iter().zip(after).all(|(step, (next, after))| took_effect(step, next, after)) {
            return None;
        }
        if took_effect(last, None, now) || self.shows.is_some_and(came_up) {
            return Some(Evidence::Effect);
        }
        let is_choice = || {
            join::control_at(&last.on, &last.action)
                .is_some_and(|chosen| chosen.role == "list item" || chosen.role.ends_with("menu item"))
        };
        closed(&first.on, last, now).then(|| if is_choice() { Evidence::Effect } else { Evidence::DialogClosed })
    }
}

/// Follows the screen after the last action until there is no use in looking on.
pub(super) struct Watch<'a> {
    goal: Goal<'a>,
    config: &'a EngineConfig,
    /// The screen since it last changed, and when that was.
    still: Option<(ScreenFrame, f64)>,
}

impl<'a> Watch<'a> {
    pub fn new(goal: Goal<'a>, config: &'a EngineConfig) -> Self {
        Self { goal, config, still: None }
    }

    /// How long the application may take.
    pub fn limit(&self) -> Duration {
        if self.goal.shows.is_some() || self.goal.front.is_some() { LIMIT.max(self.config.settle) } else { self.config.settle }
    }

    /// Whether the goal is reached `now`, or something else came up and stayed.
    pub fn is_over(&mut self, now: &ScreenFrame) -> bool {
        let patience_ms = match self.goal.evidence(now) {
            Some(Evidence::Effect) => return true,
            Some(Evidence::DialogClosed) => millis(self.config.settle),
            // The window from before can change too while the new one is on its way.
            None if self.goal.front.is_some() => return false,
            None => ELSEWHERE_MS,
        };
        let is_like = |other: &ScreenFrame| is_unchanged(other, now, self.config.max_hash_delta);
        if self.goal.steps.last().is_none_or(|last| is_like(&last.on)) {
            // The application has not answered yet.
            self.still = None;
            return false;
        }
        match &self.still {
            Some((then, since_ms)) if is_like(then) => monotonic_ms() - since_ms >= patience_ms,
            _ => {
                self.still = Some((now.clone(), monotonic_ms()));
                false
            }
        }
    }
}

/// Whether `words` are in the title or the name of the front window, or the whole label of something in it, and were
/// not when the action ran. In any other text they could be part of an error message.
fn came_up(words: &str, on: &ScreenFrame, now: &ScreenFrame) -> bool {
    let words = fold_words(words);
    let is_titled = |frame: &ScreenFrame| {
        [&frame.window_title, &frame.frontmost_app].iter().any(|title| contains_phrase(&fold_words(title), &words))
    };
    let labels = |frame: &ScreenFrame| {
        let controls = frame.controls.as_ref()?;
        let named = controls.named.iter().chain(controls.page.iter().flat_map(|page| &page.named));
        Some(named.filter(|control| fold_words(&control.label) == words).count())
    };
    let is_labelled = || labels(on).zip(labels(now)).is_some_and(|(before, after)| after > before);
    !words.is_empty() && (is_titled(now) && !is_titled(on) || is_labelled())
}

/// Whether `opening` has brought `front` to the front. If that is the browser, and it was there before, only another title
/// or window shows that it went to the page.
fn is_in_front(front: &str, opening: &Step, now: &ScreenFrame) -> bool {
    let Step { action, on, .. } = opening;
    let window = |frame: &ScreenFrame| frame.ground.as_ref().map(|ground| ground.window.clone());
    let is_meant = action.app_name.as_deref() == Some(front);
    now.frontmost_app == front && (is_meant || !same_window(on, now) || window(on) != window(now))
}

/// Whether what `last` was meant to do can be seen `now`, so that the application needs no more time for it.
pub(super) fn is_visible(last: join::Step<'_>, now: &ScreenFrame) -> bool {
    let join::Step { action, on } = last;
    join::lost_ground(on, now).is_none() && (has_done(action, on, now) || join::was_given_field(&last, now))
}

/// Whether `last` did what it was meant to, or something else is in front `now`, such as a dialog.
pub(super) fn has_led_somewhere(last: join::Step<'_>, now: &ScreenFrame) -> bool {
    is_visible(last, now) || join::has_keyboard(now, last.action) || join::has_opened(last.on, now) || !same_window(last.on, now)
}

/// Whether `click` chose something in a menu or a dialog that this answer had opened, and that has closed again:
/// the application took the choice.
fn closed(first: &ScreenFrame, click: &Step, now: &ScreenFrame) -> bool {
    let (Some(began), Some(opened), Some(ended)) = (&first.ground, &click.on.ground, &now.ground) else { return false };
    let was_open = began.window != opened.window || opened.popups > began.popups;
    let is_as_before = began.window == ended.window && first.frontmost_app_id == now.frontmost_app_id;
    let is_gone = || {
        let target = join::control_at(&click.on, &click.action);
        target.is_some_and(|target| now.controls.as_ref().is_some_and(|controls| !controls.has(target)))
    };
    click.action.kind == Kind::Click
        && click.tier.needs_no_answer()
        && was_open
        && is_as_before
        && ended.popups <= began.popups
        && is_gone()
}

fn took_effect(step: &Step, next: Option<&DesktopAction>, after: &ScreenFrame) -> bool {
    let Step { action, on, tier } = step;
    // What it was to bring up is there. A named control that was there before proves nothing.
    let has_come = |next| join::control_at(after, next).is_some_and(|new| on.controls.as_ref().is_some_and(|was| !was.has(new)));
    if next.is_some_and(|next| next.named.is_some() && has_come(next) || join::gives_field(action, next)) {
        return tier.needs_no_answer();
    }
    if !tier.needs_no_answer() || join::lost_ground(on, after).is_some() {
        return false;
    }
    match action.kind {
        // Before the text it was checked that the right field has the keyboard.
        Kind::Click | Kind::PressKey if next.is_some_and(|next| matches!(next.kind, Kind::TypeText | Kind::PressKey)) => true,
        _ => has_done(action, on, after),
    }
}

/// Whether what the `action` itself does can be read off the screen `after` it.
fn has_done(action: &DesktopAction, on: &ScreenFrame, after: &ScreenFrame) -> bool {
    match action.kind {
        Kind::Click => was_switched(action, on, after),
        Kind::TypeText if join::keeps_field(on, after) => {
            let text = |frame| Some(lines(join::focused(frame)?.text.as_deref()?));
            text(on)
                .zip(text(after))
                .is_some_and(|(was, is)| is_written(&lines(action.text.as_deref().unwrap_or_default()), &was, &is))
        }
        _ => false,
    }
}

/// Whether a field with the text `was` has `typed` in it now, in one place, and is otherwise the same. What was
/// selected there is gone. Anything else, such as a completed word, is not what was typed.
fn is_written(typed: &str, was: &str, is: &str) -> bool {
    let is_there = |(at, _): (usize, &str)| {
        let (before, after) = (&is[..at], &is[at + typed.len()..]);
        before.len() + after.len() <= was.len() && was.starts_with(before) && was.ends_with(after)
    };
    was != is && !typed.is_empty() && is.match_indices(typed).any(is_there)
}

/// Every system ends lines in its own way.
pub(super) fn lines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

fn was_switched(click: &DesktopAction, on: &ScreenFrame, after: &ScreenFrame) -> bool {
    let (Some(was), Some(is)) = (join::control_at(on, click), join::control_at(after, click)) else { return false };
    was.is_same(is) && was.is_on.is_some() && is.is_on.is_some() && was.is_on != is.is_on
}
