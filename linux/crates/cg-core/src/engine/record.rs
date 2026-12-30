//! Keeps what exactly a turn did, for a routine that is being taught, and for the comparison with what was taught when
//! it runs again. What of it may be saved is decided in [`routines`](crate::routines), which knows all that the user said
//! for the step.

use super::join;
use crate::controls::Control;
use crate::key_chord::{KeyChord, Modifier};
use crate::live_observation::is_private;
use crate::models::{ActionOutcome, DesktopAction, DesktopActionKind as Kind, Effect, ScreenFrame};
use crate::routines::{Change, Deed, Does, Recorded, Shown, Why};
use crate::text::{contains_phrase, fold_words};
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Record {
    /// Whether any of it was decided without the model.
    pub has_direct: bool,
    done: Vec<Done>,
    /// The last look at the screen.
    latest: Option<ScreenFrame>,
    last: Option<Last>,
    /// Which of them is the beginning of a text whose end is still to come.
    beginning: Option<usize>,
}

/// An action, and the screen it was done on.
pub(super) struct Done {
    pub action: DesktopAction,
    /// Without the picture.
    pub on: ScreenFrame,
    deed: Deed,
}

impl Done {
    /// What may be written down of it, for a step that the user taught with `instruction`.
    pub fn told(&self, instruction: &str) -> Recorded {
        let told = self.deed.told(instruction);
        // Such a control has a name, only not one that is enough to find it again. A tab can be called like the window.
        let target = join::control_at(&self.on, &self.action).filter(|target| target.role != "page tab");
        match (&told.does, target) {
            (Does::NotRepeatable(Why::SeveralAlike | Why::SwitchUnclear), Some(target)) => {
                let does = Does::Control {
                    role: target.role.clone(),
                    label: target.label.clone(),
                    is_on: None,
                    held: held(&self.action),
                };
                Deed { recorded: Recorded { does, ..told }, words: None }.told(instruction)
            }
            _ => told,
        }
    }
}

/// The last action, until the next one: what came of it can show late.
struct Last {
    action: DesktopAction,
    /// The screen it was done on.
    on: ScreenFrame,
    ended_ms: f64,
    /// What the pointer hit, if that may be saved.
    target: Option<Control>,
}

impl Record {
    /// `action` is over, which was done on the screen `on`.
    pub fn ended(&mut self, action: &DesktopAction, on: &ScreenFrame, outcome: &ActionOutcome, ended_ms: f64) {
        match outcome.effect() {
            Effect::Done => self.done(action, on, ended_ms),
            Effect::Nothing => {}
            Effect::Unknown => self.cut_off(action, on, ended_ms),
        }
    }

    pub fn done(&mut self, action: &DesktopAction, on: &ScreenFrame, ended_ms: f64) {
        if matches!(action.kind, Kind::Wait | Kind::Finish) {
            return;
        }
        let (mut target, mut words) = (None, None);
        let does = if on.frontmost_app_id.is_empty() && is_for_front(action) {
            Err(Why::UnknownApp)
        } else if matches!(action.kind, Kind::Click | Kind::DoubleClick | Kind::RightClick | Kind::Move) {
            hit(action, on).and_then(|control| {
                target = Some(control.clone());
                pointed(action, control, on, None)
            })
        } else {
            described(action).map(|(does, needs)| {
                words = needs;
                does
            })
        };
        self.push(action, on, does, words, target, ended_ms);
    }

    /// `action` was stopped or failed, and may have happened all the same.
    pub fn cut_off(&mut self, action: &DesktopAction, on: &ScreenFrame, ended_ms: f64) {
        if action.kind != Kind::Wait {
            self.push(action, on, Err(Why::CutOff), None, None, ended_ms);
        }
    }

    /// Only the beginning of the text of `action` was typed.
    pub fn begun_text(&mut self, action: &DesktopAction, on: &ScreenFrame, ended_ms: f64) {
        self.cut_off(action, on, ended_ms);
        self.beginning = self.done.len().checked_sub(1);
    }

    /// The rest of the text is there now too, and all of it is one action.
    pub fn completed_text(&mut self) {
        if let Some(at) = self.beginning.take() {
            self.done.remove(at);
            if at == self.done.len() {
                self.last = None;
            }
        }
    }

    /// The screen is like this `now`, before anything else was done.
    pub fn seen(&mut self, now: &ScreenFrame) {
        if self.latest.as_ref().is_none_or(|latest| latest.monotonic_ms <= now.monotonic_ms) {
            self.latest = Some(without_picture(now));
        }
        let (Some(last), Some(Done { deed, .. })) = (&mut self.last, self.done.last_mut()) else { return };
        if now.monotonic_ms < last.ended_ms {
            return;
        }
        deed.recorded.shown = Some(shown(&last.on, now));
        let Some(target) = &last.target else { return };
        if target.is_on.is_some() && state_of(target, &last.action, now).is_none() {
            // It is gone, but a look before may have shown it.
            return;
        }
        let does = pointed(&last.action, target, &last.on, Some(now));
        if does == Err(Why::Private) {
            // The title can change again, and then would no longer show it.
            last.target = None;
        }
        deed.recorded.does = does.unwrap_or_else(Does::NotRepeatable);
    }

    pub fn into_deeds(self) -> Vec<Deed> {
        self.done.into_iter().map(|done| done.deed).collect()
    }

    /// All actions, and the last look at the screen.
    pub fn into_done(self) -> (Vec<Done>, Option<ScreenFrame>) {
        (self.done, self.latest)
    }

    fn push(
        &mut self,
        action: &DesktopAction,
        on: &ScreenFrame,
        does: Result<Does, Why>,
        words: Option<String>,
        target: Option<Control>,
        ended_ms: f64,
    ) {
        self.seen(on);
        let does = does.unwrap_or_else(Does::NotRepeatable);
        let recorded = Recorded { kind: action.kind, app: on.frontmost_app_id.clone(), does, shown: None };
        self.done.push(Done { action: action.clone(), on: without_picture(on), deed: Deed { recorded, words } });
        self.last = Some(Last { action: action.clone(), on: on.clone(), ended_ms, target });
    }
}

/// Many of these are kept, and pictures are large.
fn without_picture(frame: &ScreenFrame) -> ScreenFrame {
    ScreenFrame { jpeg: Arc::default(), shades: None, ..frame.clone() }
}

/// Whether it is only right for the application in front.
fn is_for_front(action: &DesktopAction) -> bool {
    use crate::desktop_control::DesktopControl;
    action.kind.is_input() || matches!(action.control, Some(DesktopControl::Window(_)))
}

/// What the pointer hit, if its role and label say which control that was and may be saved.
fn hit<'f>(action: &DesktopAction, on: &'f ScreenFrame) -> Result<&'f Control, Why> {
    let target = join::control_at(on, action).filter(|control| !control.label.trim().is_empty()).ok_or(Why::NothingNamed)?;
    let is_content =
        join::focused(on).and_then(|field| field.text.as_deref()).is_some_and(|text| text.trim() == target.label.trim());
    if is_content || is_private(on) {
        return Err(Why::Private);
    }
    let controls = on.controls.iter().flat_map(|all| all.named.iter().chain(all.page.iter().flat_map(|page| &page.named)));
    let alike = controls.filter(|other| other.role == target.role && other.label == target.label);
    if alike.count() > 1 { Err(Why::SeveralAlike) } else { Ok(target) }
}

/// What the pointer did to `target`, going by the screen `now` if there was a look.
fn pointed(action: &DesktopAction, target: &Control, on: &ScreenFrame, now: Option<&ScreenFrame>) -> Result<Does, Why> {
    // The tab of a page or a document is called like the window that shows it.
    let is_title = |frame: &ScreenFrame| contains_phrase(&fold_words(&frame.window_title), &fold_words(&target.label));
    if target.role == "page tab" && (is_title(on) || now.is_none_or(is_title)) {
        return Err(Why::Private);
    }
    let is_on = match (target.is_on, action.kind) {
        (Some(was), Kind::Click | Kind::DoubleClick) => {
            let is = now.and_then(|now| state_of(target, action, now)).ok_or(Why::SwitchUnclear)?;
            // A click turns a switch over, unless it is a choice that was made already. Otherwise the application is late.
            let is_expected = is != was || is && target.role == "radio button" || action.kind == Kind::DoubleClick;
            Some(is_expected.then_some(is).ok_or(Why::SwitchUnclear)?)
        }
        _ => None,
    };
    Ok(Does::Control { role: target.role.clone(), label: target.label.clone(), is_on, held: held(action) })
}

/// The modifier keys that are held meanwhile, by their names.
fn held(action: &DesktopAction) -> Vec<String> {
    action.modifiers.iter().filter_map(|name| Modifier::parse(name)).map(|held| held.name().to_owned()).collect()
}

/// Whether the switch that `action` hit is on `now`.
fn state_of(target: &Control, action: &DesktopAction, now: &ScreenFrame) -> Option<bool> {
    join::control_at(now, action).filter(|control| control.is_same(target))?.is_on
}

/// What an action without a place does, and what the user must have said for it to be saved.
fn described(action: &DesktopAction) -> Result<(Does, Option<String>), Why> {
    let named = |name: &Option<String>| name.clone().filter(|name| !name.trim().is_empty());
    match action.kind {
        Kind::TypeText => {
            let text = named(&action.text).ok_or(Why::NotSaid)?;
            Ok((Does::Text(text.clone()), Some(text)))
        }
        Kind::PressKey => {
            let chord = join::chord(action).ok_or(Why::UnknownKey)?;
            // A text or a code can be entered key by key.
            let words = writes(&chord).then(|| chord.key.clone());
            Ok((Does::Keys(chord.to_string()), words))
        }
        Kind::OpenApp | Kind::FocusApp => {
            let name = named(&action.app_name).ok_or(Why::UnknownApp)?;
            let words = leads_into(&name).then(|| name.clone());
            Ok((Does::Open(name), words))
        }
        Kind::Control => Ok((Does::Desktop(action.control.ok_or(Why::NoFixedWay)?), None)),
        Kind::RunRoutine => Ok((Does::Routine(named(&action.text).ok_or(Why::NoFixedWay)?), None)),
        _ => Err(Why::NoFixedWay),
    }
}

/// Whether it writes a character.
fn writes(chord: &KeyChord) -> bool {
    chord.key.chars().count() == 1 && chord.modifiers.iter().all(|held| *held == Modifier::Shift)
}

/// Whether what is opened is more than an application or the front page of a website. The rest of an address can tell
/// what the user reads or looks for.
fn leads_into(name: &str) -> bool {
    let host = name.split_once("://").map_or(name, |(_, rest)| rest.strip_suffix('/').unwrap_or(rest));
    host.contains(['/', '\\', '?', '#', '@', ':'])
}

fn shown(on: &ScreenFrame, now: &ScreenFrame) -> Shown {
    let grounds = on.ground.as_ref().zip(now.ground.as_ref()).filter(|_| on.frontmost_app_id == now.frontmost_app_id);
    let change = grounds.map(|(was, is)| match is.popups.cmp(&was.popups) {
        _ if was.window != is.window => Change::OtherWindow,
        std::cmp::Ordering::Greater => Change::Opened,
        std::cmp::Ordering::Less => Change::Closed,
        std::cmp::Ordering::Equal => Change::Nothing,
    });
    Shown { app: now.frontmost_app_id.clone(), change }
}
