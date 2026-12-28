//! Makes the engine's actions of Skydive's commands.
//!
//! Skydive moves the pointer, holds keys and presses buttons one by one. The engine wants whole actions, which it can
//! judge, show and check. So a move waits for its click, and a held key for the one it belongs to.

use super::events::Answer;
use cg_core::key_chord::{KeyChord, Modifier};
use cg_core::models::{DesktopAction, DesktopActionKind as Kind, Point2D, WAIT_MS};
use serde_json::Value;

/// What opens an application, as a text of its own. Skydive has no command for it, only the launchers of macOS and
/// Windows.
pub const OPEN: &str = "@open ";
/// What the next action does, as a text of its own. The safety rules go by that, and a click says nothing about itself.
pub const ABOUT: &str = "@about ";
/// What the last words for the user begin with. Skydive has no other sign for its end that comes with them: a hangup
/// takes it nearly two seconds more.
pub const DONE: &str = "@done";

/// What a command came to.
#[derive(Debug, PartialEq)]
pub enum Fate {
    /// It waits for the one it belongs to.
    Open,
    Known(Answer),
    /// Whatever becomes of the action with this id.
    Of(String),
}

/// What came of the commands of one step.
#[derive(Debug, Default)]
pub struct Batch {
    pub actions: Vec<DesktopAction>,
    /// Every command by its id, in the order in which they came.
    pub commands: Vec<(String, Fate)>,
    /// What Skydive wrote for the user.
    pub said: Vec<String>,
    /// Skydive ended the task.
    pub is_over: bool,
    /// Skydive called the task done. That is the end only if it had seen what its last action did.
    pub is_called_done: bool,
}

impl Batch {
    pub fn is_waiting(&self) -> bool {
        self.commands.iter().any(|(_, fate)| *fate == Fate::Open)
    }

    fn close(&mut self, fate: impl Fn() -> Fate) {
        self.commands.iter_mut().filter(|(_, now)| *now == Fate::Open).for_each(|(_, now)| *now = fate());
    }

    /// Plans an action that all commands which are still open belong to.
    fn plan(&mut self, action: DesktopAction) {
        self.close(|| Fate::Of(action.id.clone()));
        self.actions.push(action);
    }
}

/// Where the pointer is and what is held, as far as Skydive knows.
#[derive(Debug, Default)]
pub struct Hands {
    size: (f64, f64),
    pointer: Option<Point2D>,
    /// In the service's own words.
    held: Vec<String>,
    /// The way of a drag that is not over.
    drag: Option<Vec<Point2D>>,
    /// The pointer moved, and nothing was done there yet.
    has_moved: bool,
    /// What Skydive said that its next click does.
    about: Option<String>,
    /// The same of the clicks of the last step that it said so of, with the actions' ids.
    announced: Vec<(String, String)>,
    /// What was typed last, while Skydive already planned that again on the screen before it.
    typed: Option<String>,
}

impl Hands {
    /// The size of the picture that the next commands are about.
    pub fn look(&mut self, width: u32, height: u32) {
        self.size = (width.into(), height.into());
    }

    /// A drag has begun, and its start is a place on the screen as it was then.
    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    pub fn held(&self) -> &[String] {
        &self.held
    }

    pub fn take(&mut self, id: String, command: &Value, batch: &mut Batch) {
        let kind = command["type"].as_str().unwrap_or_default();
        let kind = kind.strip_prefix("computer.").unwrap_or(kind);
        let is_label = kind == "text" && command["text"].as_str().is_some_and(|text| text.starts_with(ABOUT));
        if matches!(kind, "press" | "text" | "sleep" | "wait") && !is_label {
            // These do not happen at the pointer, so it was moved for its own sake.
            self.hover(batch);
        }
        if let Some(typed) = self.typed.take_if(|_| !matches!(kind, "ink" | "text1" | "sleep" | "wait"))
            && kind == "text"
            && command["text"] == typed
        {
            // The rest of that plan. Its beginning came too late, so this did not come with it.
            batch.commands.push((id, Fate::Known(Answer::Skipped)));
            return;
        }
        let at = batch.commands.len();
        batch.commands.push((id, Fate::Open));
        if let Some(answer) = self.understand(kind, command, batch) {
            batch.commands[at].1 = Fate::Known(answer);
        }
    }

    /// `None` if the answer depends on an action, now or later.
    fn understand(&mut self, kind: &str, command: &Value, batch: &mut Batch) -> Option<Answer> {
        let is_known = match kind {
            "move" => self.go(command),
            "click" => self.click(command, batch),
            "drag" if command["to"].is_object() => self.drag(command, batch),
            "drag" => self.grab(command),
            "scroll" => self.scroll(command, batch),
            "hold" if command["button"].is_string() => self.grab(command),
            "hold" => self.hold(command),
            "release" => match self.release(command, batch) {
                Some(()) => return None,
                None => return Some(Answer::Done),
            },
            "press" => self.press(command, batch),
            "text" => self.text(command, batch),
            "sleep" | "wait" => self.wait(command, batch),
            "ink" if command["tool"] != "text1" => None,
            "ink" | "text1" => match command["text"].as_str().map(str::trim) {
                None | Some("") => None,
                Some(text) => {
                    let last_words = text.strip_prefix(DONE).map(str::trim);
                    batch.is_called_done |= last_words.is_some();
                    let text = last_words.unwrap_or(text);
                    // It likes to say the same once more.
                    if !text.is_empty() && batch.said.last().is_none_or(|last| last != text) {
                        batch.said.push(text.to_owned());
                    }
                    return Some(Answer::Done);
                }
            },
            "stop" | "hangup" => {
                batch.is_over = true;
                return Some(Answer::Done);
            }
            _ => None,
        };
        if is_known.is_some() { None } else { Some(Answer::Unknown) }
    }

    /// Skydive tries a click again without saying anew what it does. `is_done` tells whether an action was carried out.
    pub fn keep_announcement(&mut self, is_done: impl Fn(&str) -> bool) {
        let missed = std::mem::take(&mut self.announced).into_iter().find(|(action, _)| !is_done(action));
        if let Some((_, about)) = missed {
            self.about = Some(about);
        }
    }

    /// `text` was typed, and meanwhile Skydive made another plan that did not know of it yet.
    pub fn plans_again_after(&mut self, text: String) {
        self.typed = Some(text);
    }

    /// Takes a command that was meant for a screen that is gone. It can end something, but does nothing.
    pub fn take_late(&mut self, id: String, command: &Value, batch: &mut Batch) {
        let kind = command["type"].as_str().unwrap_or_default();
        if matches!(kind.strip_prefix("computer.").unwrap_or(kind), "release" | "ink" | "text1" | "stop" | "hangup") {
            self.take(id, command, batch);
            for action in batch.actions.drain(..) {
                let missed = batch.commands.iter_mut().filter(|(_, fate)| *fate == Fate::Of(action.id.clone()));
                missed.for_each(|(_, fate)| *fate = Fate::Known(Answer::Skipped));
            }
        } else {
            batch.commands.push((id, Fate::Known(Answer::Skipped)));
        }
    }

    /// Nothing more is coming for now that an open command could belong to.
    pub fn settle(&mut self, batch: &mut Batch) {
        if self.drag.is_none() {
            self.hover(batch);
        }
        // Holding a key or a button shows only in what is done with it, which then has a result of its own.
        batch.close(|| Fate::Known(Answer::Done));
    }

    /// Moves the pointer where nothing else is done, which can show a menu or a hint.
    fn hover(&mut self, batch: &mut Batch) {
        if std::mem::take(&mut self.has_moved) {
            batch.plan(at(self.pointer, Kind::Move));
        }
    }

    fn act(&mut self, mut action: DesktopAction, batch: &mut Batch) {
        self.has_moved = false;
        if matches!(action.kind, Kind::Click | Kind::DoubleClick | Kind::RightClick | Kind::Drag)
            && let Some(about) = self.about.take()
        {
            action.reason.clone_from(&about);
            self.announced.push((action.id.clone(), about));
        }
        batch.plan(action);
    }

    fn go(&mut self, command: &Value) -> Option<()> {
        let from = self.pointer.unwrap_or(self.middle());
        let to = Point2D::new(axis(&command["x"], from.x)?, axis(&command["y"], from.y)?);
        let has_moved = self.pointer.replace(to) != Some(to);
        match &mut self.drag {
            Some(way) => way.push(to),
            None => self.has_moved |= has_moved,
        }
        Some(())
    }

    fn click(&mut self, command: &Value, batch: &mut Batch) -> Option<()> {
        if self.drag.is_some() {
            return None;
        }
        let kind = match (
            command["button"].as_str().unwrap_or("left"),
            command["count"].as_u64().or(command["clicks"].as_u64()).unwrap_or(1),
        ) {
            ("left", 1) => Kind::Click,
            ("left", 2) => Kind::DoubleClick,
            ("right", 1) => Kind::RightClick,
            _ => return None,
        };
        if !command["x"].is_null() {
            self.go(command)?;
        }
        self.pointer?;
        let action = DesktopAction { modifiers: self.held.clone(), ..at(self.pointer, kind) };
        let twice = (Kind::Click, Kind::Click);
        let before = batch.actions.last_mut().filter(|before| {
            let is_same = before.start() == action.start() && before.modifiers == action.modifiers;
            !self.has_moved && self.about.is_none() && is_same && (before.kind, kind) == twice
        });
        if let Some(before) = before {
            before.kind = Kind::DoubleClick;
            let id = before.id.clone();
            batch.close(|| Fate::Of(id.clone()));
        } else {
            self.act(action, batch);
        }
        Some(())
    }

    fn grab(&mut self, command: &Value) -> Option<()> {
        let is_free = self.drag.is_none() && self.held.is_empty();
        if !is_free || command["button"].as_str().unwrap_or("left") != "left" {
            return None;
        }
        self.drag = Some(vec![self.pointer?]);
        self.has_moved = false;
        Some(())
    }

    /// A drag that says where it goes.
    fn drag(&mut self, command: &Value, batch: &mut Batch) -> Option<()> {
        if command["from"].is_object() && self.drag.is_none() {
            self.go(&command["from"])?;
        }
        self.grab(command)?;
        let way = self.go(&command["to"]).and(self.drag.take());
        self.drag = None;
        self.let_go(way?, batch)
    }

    fn let_go(&mut self, way: Vec<Point2D>, batch: &mut Batch) -> Option<()> {
        let (from, to) = (*way.first()?, *way.last()?);
        if way.len() < 2 {
            // The button went down and up in one place.
            self.act(at(Some(from), Kind::Click), batch);
            return Some(());
        }
        let mut action = at(Some(from), Kind::Drag);
        (action.to_x, action.to_y) = (Some(to.x), Some(to.y));
        action.points = (way.len() > 2).then_some(way);
        self.act(action, batch);
        Some(())
    }

    fn scroll(&mut self, command: &Value, batch: &mut Batch) -> Option<()> {
        let distance = |name: &str| command[name].as_f64().or(command[format!("delta_{}", &name[1..])].as_f64()).unwrap_or(0.0);
        let (dx, dy) = (distance("dx"), distance("dy"));
        if dx == 0.0 && dy == 0.0 {
            return None;
        }
        if !command["x"].is_null() && !command["y"].is_null() {
            self.go(command)?;
        }
        let mut action = at(Some(self.pointer.unwrap_or(self.middle())), Kind::Scroll);
        // Both count like a wheel: positive is left and up.
        (action.delta_x, action.delta_y) = (Some(dx), Some(dy));
        action.modifiers.clone_from(&self.held);
        self.act(action, batch);
        Some(())
    }

    fn hold(&mut self, command: &Value) -> Option<()> {
        let key = command["key"].as_str().filter(|key| Modifier::parse(key).is_some())?;
        if !self.held.iter().any(|held| held == key) {
            self.held.push(key.to_owned());
        }
        Some(())
    }

    /// `None` if nothing has to be done for it.
    fn release(&mut self, command: &Value, batch: &mut Batch) -> Option<()> {
        if let Some(key) = command["key"].as_str() {
            self.held.retain(|held| held != key);
            return None;
        }
        if command["button"].is_null() {
            self.held.clear();
        }
        let way = self.drag.take()?;
        self.let_go(way, batch)
    }

    fn press(&mut self, command: &Value, batch: &mut Batch) -> Option<()> {
        let key = command["key"].as_str().or(command["character"].as_str())?;
        KeyChord::parse(key, &self.held)?;
        let modifiers = self.held.clone();
        self.act(DesktopAction { key: Some(key.into()), modifiers, ..DesktopAction::new(Kind::PressKey) }, batch);
        Some(())
    }

    fn text(&mut self, command: &Value, batch: &mut Batch) -> Option<()> {
        let text = command["text"].as_str().filter(|text| !text.is_empty())?;
        if let Some(about) = text.strip_prefix(ABOUT) {
            self.about = Some(about.trim().to_owned());
            return Some(());
        }
        let action = match text.strip_prefix(OPEN).map(str::trim) {
            Some("") => return None,
            Some(name) => DesktopAction { app_name: Some(name.into()), ..DesktopAction::new(Kind::OpenApp) },
            None => DesktopAction { text: Some(text.into()), ..DesktopAction::new(Kind::TypeText) },
        };
        self.act(action, batch);
        Some(())
    }

    fn wait(&mut self, command: &Value, batch: &mut Batch) -> Option<()> {
        let seconds = command["seconds"].as_f64().or(command["duration"].as_f64());
        let ms = command["ms"].as_f64().or(seconds.map(|seconds| seconds * 1_000.0));
        self.act(
            DesktopAction {
                duration_ms: ms.map(|ms| (ms as i64).clamp(*WAIT_MS.start(), *WAIT_MS.end())),
                ..DesktopAction::new(Kind::Wait)
            },
            batch,
        );
        Some(())
    }

    fn middle(&self) -> Point2D {
        Point2D::new(self.size.0 / 2.0, self.size.1 / 2.0)
    }
}

fn at(point: Option<Point2D>, kind: Kind) -> DesktopAction {
    DesktopAction { x: point.map(|point| point.x), y: point.map(|point| point.y), ..DesktopAction::new(kind) }
}

/// A place, or a way from `from`.
fn axis(value: &Value, from: f64) -> Option<f64> {
    value.as_f64().or(value["absolute"].as_f64()).or_else(|| Some(from + value["relative"].as_f64()?))
}
