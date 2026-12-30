//! The screen that the next action of an answer rests on, and how long to wait for it.
//!
//! What the model saw already is looked at once more, as [`join`] describes. What it only expects, because
//! the action before brings it up, is waited for: a control that it called by its name, or a field that a
//! shortcut gives the keyboard to. The model is asked again only if that does not come.

use super::EngineConfig;
use super::fence::{difference, millis};
use super::hand::{Cancelled, Hand, POLL};
use super::join::{self, Step};
use super::proof;
use crate::clock::monotonic_ms;
use crate::controls::Control;
use crate::coordinates::ImageMapping;
use crate::models::{DesktopAction, DesktopActionKind as Kind, Point2D, ScreenFrame};
use crate::text::{contains_term, fold_words};
use std::time::Duration;
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};
use tokio_util::sync::DropGuard;

/// How long an application may take to bring up what is expected.
const LIMIT_MS: f64 = 5_000.0;
/// The same once something else has opened and then stayed as it is: probably it is called something else.
const OPENED_MS: f64 = 450.0;
/// The same if only the picture changed. Also for a field, since many applications do not tell of theirs, and for
/// a name that the user said, since the model may know what is meant.
const CHANGED_MS: f64 = 1_500.0;
/// Pause between two questions whether a field is selected.
const SELECTION_POLL: Duration = Duration::from_millis(10);

/// What the buttons of a dialog are called.
const ANSWERS: &[&str] = &[
    "ok",
    "okay",
    "yes",
    "no",
    "cancel",
    "close",
    "save",
    "delete",
    "remove",
    "discard",
    "apply",
    "accept",
    "allow",
    "confirm",
    "continue",
    "next",
    "done",
    "open",
    "send",
    "si",
    "cancelar",
    "cerrar",
    "guardar",
    "eliminar",
    "borrar",
    "descartar",
    "aplicar",
    "aceptar",
    "permitir",
    "confirmar",
    "continuar",
    "siguiente",
    "listo",
    "abrir",
    "enviar",
];

/// The next action with what it rests on.
pub(super) enum Next {
    /// A name has become a place on this screen.
    Ready(Box<(ScreenFrame, DesktopAction)>),
    /// Why the model has to look again, at this screen if there is one.
    Unclear(String, Option<ScreenFrame>),
}

impl Next {
    fn ready(now: ScreenFrame, action: DesktopAction) -> Self {
        Self::Ready(Box::new((now, action)))
    }
}

/// Whether `next` needs no more than to see that `last` worked. Suggestions come after a text: Enter or Tab could take
/// one, and one can cover what is clicked next.
fn can_tell(last: Step<'_>, next: &DesktopAction) -> bool {
    match last.action.kind {
        Kind::Click => next.kind != Kind::PressKey,
        Kind::PressKey => join::writes(next),
        _ => false,
    }
}

/// What came before an action.
#[derive(Clone, Copy)]
pub(super) struct Trail<'a> {
    /// The screen that the answer rests on.
    pub seen: &'a ScreenFrame,
    /// `None` for the first action of an answer.
    pub last: Option<Step<'a>>,
    /// When that ended.
    pub since_ms: f64,
    /// The user named each step, so nobody has to judge what one of them leads to.
    pub is_told: bool,
}

/// The pointer on its way to where the next click will probably be, while the screen is still being looked at.
/// It presses nothing. Dropping this stops it.
struct Approach {
    to: Point2D,
    moving: JoinHandle<()>,
    _stop: DropGuard,
}

impl Hand {
    /// Finds what `next` rests on after `trail`.
    pub async fn follow(&self, trail: Trail<'_>, next: &DesktopAction) -> Result<Next, Cancelled> {
        let config = &self.shared.config;
        let Trail { seen, last, since_ms, is_told } = trail;
        let is_expected = |last: Step<'_>| join::gives_field(last.action, next) || is_told && next.kind == Kind::TypeText;
        if next.named.is_some() || last.is_some_and(is_expected) {
            return self.expect(&Expected { trail, next, config }).await;
        }
        let Some(last) = last else { return Ok(Next::ready(seen.clone(), next.clone())) };
        if self.once_selected(last, since_ms, next).await? {
            return Ok(Next::ready(last.on.clone(), next.clone()));
        }
        if is_told && next.kind == Kind::PressKey && (last.action.kind == Kind::Click || last.action.kind.opens()) {
            return self.press_after(last, since_ms, next).await;
        }
        let mut approach = None;
        // A click that was not needed has changed nothing.
        let now = if join::had_keyboard(&last) {
            Ok(last.on.clone())
        } else {
            self.approach(&mut approach, next, last.on);
            let mut has_answered = |now: &ScreenFrame| proof::is_visible(last, now) || join::has_edited(last, now);
            // Nothing answers a wait.
            let limit = if last.action.kind == Kind::Wait { Duration::ZERO } else { config.settle };
            self.look_after(since_ms, limit, can_tell(last, next).then_some(&mut has_answered)).await?
        };
        let found = match now {
            // A key can be for what the step before opened, but not after a text.
            Ok(now) if is_told && !(last.action.kind == Kind::TypeText && next.kind == Kind::PressKey) => {
                match join::lost_ground(last.on, &now).filter(|_| next.kind.uses_coordinates()) {
                    None => Next::ready(now, next.clone()),
                    Some(reason) => Next::Unclear(reason.into(), Some(now)),
                }
            }
            Ok(now) => self.once_answered(trail, last, next, now).await?,
            Err(reason) => Next::Unclear(reason, None),
        };
        self.arrive(approach, &found).await;
        Ok(found)
    }

    /// Whether `next` replaces what `last` selects, and may do so without a look once that is selected. What needs the
    /// user's yes is always looked at first.
    fn goes_by_selection(&self, last: Step<'_>, next: &DesktopAction) -> bool {
        let is_on = self.shared.config.types_over_once_selected;
        is_on && join::types_over(last, next) && self.judge(next, last.on).tier.needs_no_answer()
    }

    /// Waits until the field tells that `last` has selected all of it. False if it does not within the usual pause, or
    /// cannot tell. Then a look has to show what `next` rests on.
    async fn once_selected(&self, last: Step<'_>, since_ms: f64, next: &DesktopAction) -> Result<bool, Cancelled> {
        if !self.goes_by_selection(last, next) {
            return Ok(false);
        }
        let selected = async {
            while let Some(now) = self.shared.screen.selection().await {
                if join::is_selected(last.on, &now) {
                    return true;
                }
                sleep(SELECTION_POLL).await;
            }
            false
        };
        let left_ms = (since_ms + millis(self.shared.config.settle) - monotonic_ms()).max(0.0);
        let selected = timeout(Duration::from_secs_f64(left_ms / 1_000.0), selected);
        let is_selected = self.cancel.run_until_cancelled(selected).await;
        self.live()?;
        Ok(matches!(is_selected, Some(Ok(true))))
    }

    /// Whether `next` still replaces all of the field that `last` selected, so that it needs no look.
    pub async fn is_still_selected(&self, last: Step<'_>, next: &DesktopAction) -> bool {
        self.goes_by_selection(last, next)
            && self.shared.screen.selection().await.is_some_and(|now| join::is_selected(last.on, &now))
    }

    /// Until when `next`, judged `on` this screen, has to watch that its field keeps the keyboard: to the end of the usual
    /// pause after `last`, which ended at `since_ms`. `None` if there was a look since, which comes after that pause.
    pub fn watched_until(&self, last: Step<'_>, since_ms: f64, next: &DesktopAction, on: &ScreenFrame) -> Option<f64> {
        let has_looked = on.sequence != last.on.sequence;
        (!has_looked && self.goes_by_selection(last, next)).then(|| since_ms + millis(self.shared.config.settle))
    }

    /// Whether `next` can follow on the screen `now`, or on a later one if the application is only slow to answer.
    async fn once_answered(
        &self,
        trail: Trail<'_>,
        last: Step<'_>,
        next: &DesktopAction,
        mut now: ScreenFrame,
    ) -> Result<Next, Cancelled> {
        // An application that was late has only begun to answer, so it gets as long again as any other.
        let (mut was_late, mut right_since) = (false, None);
        loop {
            match join::objection(trail.seen, last, next, &now, &self.shared.config) {
                None => {
                    let since = *right_since.get_or_insert_with(monotonic_ms);
                    let has_settled = monotonic_ms() - since >= millis(self.shared.config.settle);
                    if !was_late || has_settled || can_tell(last, next) && proof::is_visible(last, &now) {
                        return Ok(Next::ready(now, next.clone()));
                    }
                }
                Some(objection) if objection.may_pass && monotonic_ms() - trail.since_ms < CHANGED_MS => {
                    (was_late, right_since) = (true, None);
                }
                Some(objection) => return Ok(Next::Unclear(objection.reason, Some(now))),
            }
            self.sleep(POLL).await?;
            let later = self.shared.screen.fresh_frame().await;
            self.live()?;
            match later {
                Ok(later) => now = later,
                Err(error) => return Ok(Next::Unclear(error.to_string(), None)),
            }
        }
    }

    /// Waits until `last` has led somewhere, since a key that the user named can be meant for what it opens.
    async fn press_after(&self, last: Step<'_>, since_ms: f64, press: &DesktopAction) -> Result<Next, Cancelled> {
        let settle_ms = millis(self.shared.config.settle);
        let mut is_there = |now: &ScreenFrame| now.monotonic_ms - since_ms >= settle_ms && proof::has_led_somewhere(last, now);
        let now = self.look_after(since_ms, Duration::from_secs_f64(CHANGED_MS / 1_000.0), Some(&mut is_there)).await?;
        Ok(match now {
            Ok(now) if is_there(&now) => Next::ready(now, press.clone()),
            Ok(now) => Next::Unclear("nothing shows that the step before did something".into(), Some(now)),
            Err(reason) => Next::Unclear(reason, None),
        })
    }

    /// Sends the pointer ahead to a click that needs no question, if it is not on its way there.
    fn approach(&self, approach: &mut Option<Approach>, click: &DesktopAction, on: &ScreenFrame) {
        let Some(to) = click.primary_point().filter(|_| click.kind == Kind::Click) else { return };
        let is_harmless = || self.judge(click, on).tier.needs_no_answer();
        if approach.as_ref().is_some_and(|under_way| under_way.to == to) || !is_harmless() || !self.user_quiet_left().is_zero() {
            return;
        }
        let cancel = self.cancel.child_token();
        let (shared, stop, click, on) = (self.shared.clone(), cancel.clone().drop_guard(), click.clone(), on.clone());
        let moving = tokio::spawn(async move {
            let _in_use = shared.desktop_in_use.lock().await;
            if !cancel.is_cancelled() {
                // What goes wrong here shows again when the click itself needs the pointer there.
                let _ = shared.desktop.prepare_pointer(&click, &on, &cancel).await;
            }
        });
        *approach = Some(Approach { to, moving, _stop: stop });
    }

    /// Lets the pointer arrive if it goes where the click is.
    async fn arrive(&self, approach: Option<Approach>, found: &Next) {
        if let (Some(Approach { to, moving, _stop }), Next::Ready(ready)) = (approach, found)
            && ready.1.primary_point() == Some(to)
        {
            let _ = moving.await;
        }
    }

    /// Waits until it is there and stays where it is.
    async fn expect(&self, expected: &Expected<'_>) -> Result<Next, Cancelled> {
        // The screen of the look before, what was seen on it, and since when it looks like that.
        let mut before: Option<(ScreenFrame, Option<DesktopAction>, f64)> = None;
        let mut approach = None;
        loop {
            let now = self.shared.screen.fresh_frame().await;
            self.live()?;
            let waited_ms = monotonic_ms() - expected.trail.since_ms;
            let now = match now {
                Ok(now) => now,
                Err(error) if waited_ms > LIMIT_MS => return Ok(Next::Unclear(error.to_string(), None)),
                // Such as while another window comes to the front.
                Err(_) => {
                    before = None;
                    self.sleep(POLL).await?;
                    continue;
                }
            };
            let found = expected.on(&now);
            let likely = found.clone().or_else(|| expected.likely(&now));
            if let Some(likely) = &likely {
                self.approach(&mut approach, likely, &now);
            }
            let place = |action: &Option<DesktopAction>| action.as_ref().map(DesktopAction::start);
            let is_as_before = |(then, had, _): &(ScreenFrame, Option<DesktopAction>, f64)| {
                difference(then, &now, 0.0, false, expected.config).is_none() && place(had) == place(&likely)
            };
            let since = before.as_ref().filter(|before| is_as_before(before)).map(|(.., since)| *since);
            if let (Some(_), Some(action)) = (since, &found) {
                let found = Next::ready(now, action.clone());
                self.arrive(approach, &found).await;
                return Ok(found);
            }
            let still_ms = since.map_or(0.0, |since| monotonic_ms() - since);
            if waited_ms > LIMIT_MS || found.is_none() && still_ms >= expected.patience_ms(&now) {
                return Ok(Next::Unclear(expected.missing(), Some(now)));
            }
            before = Some((now, likely, since.unwrap_or_else(monotonic_ms)));
            self.sleep(POLL).await?;
        }
    }
}

/// An action that rests on something which was not there when the model looked.
struct Expected<'a> {
    trail: Trail<'a>,
    next: &'a DesktopAction,
    config: &'a EngineConfig,
}

impl Expected<'_> {
    /// The action as it is on the screen `now`, if what it needs is there.
    fn on(&self, now: &ScreenFrame) -> Option<DesktopAction> {
        let Trail { seen, last, since_ms, is_told } = self.trail;
        let has_settled = now.monotonic_ms - since_ms >= millis(self.config.settle);
        let Some(name) = self.next.named.as_deref() else {
            let is_right = last.is_some_and(|last| join::got_field(last.on, now));
            let is_meant = last.is_some_and(|last| join::is_field_for(last, self.next, now));
            return (is_right || is_told && has_settled && is_meant).then(|| self.next.clone());
        };
        if self.awaits_opening(now) {
            return None;
        }
        let (controls, known) = (now.controls.as_ref()?, seen.controls.as_ref()?);
        // What was just clicked is not what that click brings up, even if it has changed.
        let clicked = last.filter(|last| last.action.kind == Kind::Click);
        let clicked = clicked.and_then(|last| join::control_at(last.on, last.action));
        let is_new = |control: &Control| !known.has(control) && clicked.is_none_or(|clicked| !clicked.is_same(control));
        if let Some(control) = controls.named(name, is_new) {
            return self.click(control, now);
        }
        // The model may not have noticed that it is there already. Then it is a click like any other.
        let click = self.click(controls.named(name, |control| known.has(control))?, now)?;
        let Some(last) = last else { return Some(click) };
        let seen_click = DesktopAction { named: None, ..click.clone() };
        let is_right = || {
            if is_told {
                // A dialog that is still opening can have one too, and then that is meant.
                let is_late = || now.monotonic_ms - since_ms >= CHANGED_MS && join::lost_ground(last.on, now).is_none();
                !contains_term(&fold_words(name), ANSWERS) || proof::is_visible(last, now) || is_late()
            } else {
                join::objection(seen, last, &seen_click, now, self.config).is_none()
            }
        };
        (has_settled && is_right()).then_some(click)
    }

    /// Whether what the user had opened just before is still to come, so that a name on the screen `now` is not meant.
    fn awaits_opening(&self, now: &ScreenFrame) -> bool {
        let Trail { last, since_ms, is_told, .. } = self.trail;
        let opening = last.filter(|last| is_told && last.action.kind.opens());
        opening.is_some_and(|last| {
            // Then nothing has to change, but a new window can still come.
            let was_in_front = last.action.app_name.as_ref() == Some(&last.on.frontmost_app);
            let is_late = now.monotonic_ms - since_ms >= CHANGED_MS;
            !proof::has_led_somewhere(last, now) && !(was_in_front && is_late)
        })
    }

    /// What the user named and is there already will most likely be it, unless something has opened or is to come.
    fn likely(&self, now: &ScreenFrame) -> Option<DesktopAction> {
        if self.awaits_opening(now) {
            return None;
        }
        let last = self.trail.last.filter(|last| self.trail.is_told && !join::has_opened(last.on, now))?;
        let is_other = |control: &Control| join::control_at(last.on, last.action).is_none_or(|clicked| !clicked.is_same(control));
        self.click(now.controls.as_ref()?.named(self.next.named.as_deref()?, is_other)?, now)
    }

    fn click(&self, control: &Control, now: &ScreenFrame) -> Option<DesktopAction> {
        let pixel = ImageMapping::from(now).from_screen(control.place?.center())?;
        // The safety rules read the control's own label as well as what the model calls the click.
        let said = &self.next.reason;
        let reason = if said.contains(&control.label) { said.clone() } else { format!("{said}: {}", control.label) };
        Some(DesktopAction { x: Some(pixel.x), y: Some(pixel.y), reason, ..self.next.clone() })
    }

    /// How long the screen `now` may stay as it is without it.
    fn patience_ms(&self, now: &ScreenFrame) -> f64 {
        let is_on_page = |name: &String| now.controls.as_ref().is_some_and(|controls| controls.is_on_page(name));
        let from = self.trail.last.map_or(self.trail.seen, |last| last.on);
        let is_on_new_page = |name: &String| is_on_page(name) && !self.awaits_opening(now);
        if self.next.named.as_ref().is_some_and(|name| self.trail.seen.controls.is_none() || is_on_new_page(name)) {
            // Waiting does not help to find it.
            0.0
        } else if join::has_opened(from, now) && (!self.trail.is_told || join::lost_ground(from, now).is_some()) {
            OPENED_MS
        } else if self.trail.is_told || self.next.named.is_none() || difference(from, now, 0.0, false, self.config).is_some() {
            CHANGED_MS
        } else {
            LIMIT_MS
        }
    }

    /// For the model.
    fn missing(&self) -> String {
        match &self.next.named {
            Some(name) => format!("nothing to click that is called {name:?} appeared, or more than one"),
            None => "no text field got the keyboard".into(),
        }
    }
}
