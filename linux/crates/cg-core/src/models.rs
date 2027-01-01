//! Data shared by the engine, the model providers and the desktop layer.
//!
//! Global screen points have their origin at the top left of the desktop and Y grows downward, in
//! logical (scaled) units. Image pixels have their origin at the top left of the captured frame.

use crate::controls::Controls;
use crate::desktop_control::DesktopControl;
use crate::movement::Shades;
use crate::ports::LiveScreen;
use serde::{Deserialize, Serialize};
use std::ops::RangeInclusive;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Point2D {
    pub x: f64,
    pub y: f64,
}

impl Point2D {
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }

    pub fn distance(self, other: Self) -> f64 {
        (other.x - self.x).hypot(other.y - self.y)
    }

    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Rect2D {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect2D {
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self { x, y, width, height }
    }
    pub fn min_x(&self) -> f64 {
        self.x
    }
    pub fn min_y(&self) -> f64 {
        self.y
    }
    pub fn max_x(&self) -> f64 {
        self.x + self.width
    }
    pub fn max_y(&self) -> f64 {
        self.y + self.height
    }
    pub fn center(&self) -> Point2D {
        Point2D::new(self.x + self.width / 2.0, self.y + self.height / 2.0)
    }
    pub fn overlaps(&self, other: Self) -> bool {
        self.x < other.max_x() && other.x < self.max_x() && self.y < other.max_y() && other.y < self.max_y()
    }
    pub fn contains(&self, p: Point2D) -> bool {
        p.x >= self.min_x() && p.x <= self.max_x() && p.y >= self.min_y() && p.y <= self.max_y()
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct DisplayDescriptor {
    pub id: u32,
    /// Position and size on the desktop, in global screen points.
    pub bounds: Rect2D,
    /// Pixels per point; fractional values are normal on Wayland.
    pub scale_factor: f64,
}

/// How much of `ax_summary` the model gets, in characters.
pub const MAX_SUMMARY_CHARS: usize = 16_000;

/// The default one shows nothing, for a question that is about no screen.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ScreenFrame {
    pub sequence: u64,
    /// Capture time on [`crate::clock::monotonic_ms`].
    pub monotonic_ms: f64,
    pub display: DisplayDescriptor,
    pub image_width: u32,
    pub image_height: u32,
    pub jpeg: Arc<[u8]>,
    pub perceptual_hash: u64,
    pub frontmost_app: String,
    /// Desktop file id of the front window's application, for example `org.kde.dolphin`, or its bundle id.
    pub frontmost_app_id: String,
    pub window_title: String,
    pub ax_summary: String,
    /// Whether `ax_summary` tells what is in every part of the front window.
    pub is_described: bool,
    /// What the front window consists of, if it could be read. It never leaves the machine.
    pub controls: Option<Arc<Controls>>,
    /// What input that follows on another action rests on. `None` if no window is in front.
    pub ground: Option<Ground>,
    /// What tells how far a scroll went. It never leaves the machine.
    pub shades: Option<Arc<Shades>>,
}

/// What an action leaves behind for the next one of the same answer, which gets no new look by the
/// model. It never leaves the machine.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Ground {
    /// The desktop's own id of the front window.
    pub window: String,
    /// How many dialogs and menus are open in it, as far as it tells.
    pub popups: usize,
    /// How many lists it shows. One that suggests how to go on changes what Enter does.
    pub lists: usize,
    /// `None` if something else than a text field has the keyboard, or if that is not certain.
    pub field: Option<Field>,
}

/// A text field that has the keyboard. Never one that holds a password, a code or a card number, and
/// never a terminal.
#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    /// The same for as long as the field exists, and no other field has it.
    pub id: String,
    /// Global screen points. `None` for one in a [`Page`](crate::controls::Page).
    pub place: Option<Rect2D>,
    /// All that is written in it. Of a very long text only the beginning, and `None` if it is not known.
    pub text: Option<String>,
    /// Whether it takes a new text without the keyboard, and nothing gets lost by that.
    pub can_be_set: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AnnotationKind {
    HighlightBox,
    TargetRing,
    Arrow,
    Callout,
    Underline,
    Freehand,
}

impl AnnotationKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::HighlightBox => "highlightBox",
            Self::TargetRing => "targetRing",
            Self::Arrow => "arrow",
            Self::Callout => "callout",
            Self::Underline => "underline",
            Self::Freehand => "freehand",
        }
    }
}

pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// A drawing over the screen. All coordinates are image pixels of the captured frame.
#[derive(Debug, Clone, PartialEq)]
pub struct ScreenAnnotation {
    pub id: String,
    pub kind: AnnotationKind,
    pub rect: Option<Rect2D>,
    pub point: Option<Point2D>,
    pub to_point: Option<Point2D>,
    /// One freehand stroke.
    pub points: Option<Vec<Point2D>>,
    /// Several freehand strokes in one annotation.
    pub strokes: Option<Vec<Vec<Point2D>>>,
    pub label: Option<String>,
    pub color_hex: String,
    pub ttl_seconds: f64,
}

impl ScreenAnnotation {
    pub fn new(kind: AnnotationKind) -> Self {
        Self {
            id: new_id(),
            kind,
            rect: None,
            point: None,
            to_point: None,
            points: None,
            strokes: None,
            label: None,
            color_hex: "#F7D96E".into(),
            ttl_seconds: 6.0,
        }
    }
}

/// Through what an action changes anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// The pointer, at a place on the captured frame.
    Pointer,
    /// The keyboard, which the front window has.
    Keyboard,
    /// It brings another window to the front.
    OtherWindow,
    /// A script uses the pointer and the keyboard by itself.
    Script,
    /// The desktop or the executor does it, apart from the windows' content.
    System,
    /// The engine does it, and the executor never gets it.
    Engine,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DesktopActionKind {
    Click,
    DoubleClick,
    RightClick,
    Move,
    Drag,
    DrawPath,
    Scroll,
    /// Scrolls until `text` is in view, or without one until the end.
    ScrollTo,
    TypeText,
    PressKey,
    OpenApp,
    FocusApp,
    Wait,
    Annotate,
    ClearAnnotations,
    SystemNotify,
    RunScript,
    /// Does the steps of a saved routine again. The engine does it.
    RunRoutine,
    /// Watches in the background until `text` has happened, and then tells the user. The engine does it.
    Watch,
    /// Asks the desktop itself for `control`. Only Skyplane chooses it, never the model.
    #[serde(skip_deserializing)]
    Control,
    Finish,
}

impl DesktopActionKind {
    /// Those that the model can choose.
    pub const ALL: [Self; 20] = [
        Self::Click,
        Self::DoubleClick,
        Self::RightClick,
        Self::Move,
        Self::Drag,
        Self::DrawPath,
        Self::Scroll,
        Self::ScrollTo,
        Self::TypeText,
        Self::PressKey,
        Self::OpenApp,
        Self::FocusApp,
        Self::Wait,
        Self::Annotate,
        Self::ClearAnnotations,
        Self::SystemNotify,
        Self::RunScript,
        Self::RunRoutine,
        Self::Watch,
        Self::Finish,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Click => "click",
            Self::DoubleClick => "doubleClick",
            Self::RightClick => "rightClick",
            Self::Move => "move",
            Self::Drag => "drag",
            Self::DrawPath => "drawPath",
            Self::Scroll => "scroll",
            Self::ScrollTo => "scrollTo",
            Self::TypeText => "typeText",
            Self::PressKey => "pressKey",
            Self::OpenApp => "openApp",
            Self::FocusApp => "focusApp",
            Self::Wait => "wait",
            Self::Annotate => "annotate",
            Self::ClearAnnotations => "clearAnnotations",
            Self::SystemNotify => "systemNotify",
            Self::RunScript => "runScript",
            Self::RunRoutine => "runRoutine",
            Self::Watch => "watch",
            Self::Control => "control",
            Self::Finish => "finish",
        }
    }

    pub fn reach(self) -> Reach {
        match self {
            Self::Click
            | Self::DoubleClick
            | Self::RightClick
            | Self::Move
            | Self::Drag
            | Self::DrawPath
            | Self::Scroll
            | Self::ScrollTo => Reach::Pointer,
            Self::TypeText | Self::PressKey => Reach::Keyboard,
            Self::OpenApp | Self::FocusApp => Reach::OtherWindow,
            Self::RunScript => Reach::Script,
            Self::Wait | Self::SystemNotify | Self::Control => Reach::System,
            Self::Annotate | Self::ClearAnnotations | Self::RunRoutine | Self::Watch | Self::Finish => Reach::Engine,
        }
    }

    /// Actions aimed at a point on the captured frame.
    pub fn uses_coordinates(self) -> bool {
        self.reach() == Reach::Pointer
    }

    /// Input that goes to the window which the model saw, and is only right for that.
    pub fn is_input(self) -> bool {
        matches!(self.reach(), Reach::Pointer | Reach::Keyboard)
    }

    /// Whether it brings another window to the front.
    pub fn opens(self) -> bool {
        self.reach() == Reach::OtherWindow
    }

    pub fn scrolls(self) -> bool {
        matches!(self, Self::Scroll | Self::ScrollTo)
    }
}

/// The waits that are carried out, in milliseconds.
pub const WAIT_MS: RangeInclusive<i64> = 10..=5_000;
pub const DEFAULT_WAIT_MS: i64 = 250;

/// One desktop step proposed by the model. Coordinates are image pixels of the captured frame.
#[derive(Debug, Clone, PartialEq)]
pub struct DesktopAction {
    pub id: String,
    pub kind: DesktopActionKind,
    /// What a click is meant for, by its label, instead of a place: something that the model expects but does not
    /// see yet. The engine finds the place.
    pub named: Option<String>,
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub to_x: Option<f64>,
    pub to_y: Option<f64>,
    /// Waypoints of one freehand stroke or curved drag.
    pub points: Option<Vec<Point2D>>,
    /// Several strokes drawn one after another by a single `drawPath`.
    pub strokes: Option<Vec<Vec<Point2D>>>,
    /// How far to scroll, in pixels of the picture: positive is left and up, as a wheel turns.
    pub delta_x: Option<f64>,
    pub delta_y: Option<f64>,
    /// For `runScript` its source, for `runRoutine` the name of the routine, for `scrollTo` what has to come into
    /// view, and for `watch` what has to happen.
    pub text: Option<String>,
    pub key: Option<String>,
    pub modifiers: Vec<String>,
    pub app_name: Option<String>,
    pub duration_ms: Option<i64>,
    pub annotation: Option<ScreenAnnotation>,
    pub control: Option<DesktopControl>,
    pub reason: String,
}

impl DesktopAction {
    pub fn new(kind: DesktopActionKind) -> Self {
        Self {
            id: new_id(),
            kind,
            named: None,
            x: None,
            y: None,
            to_x: None,
            to_y: None,
            points: None,
            strokes: None,
            delta_x: None,
            delta_y: None,
            text: None,
            key: None,
            modifiers: Vec::new(),
            app_name: None,
            duration_ms: None,
            annotation: None,
            control: None,
            reason: String::new(),
        }
    }

    /// How long a wait lasts.
    pub fn wait_ms(&self) -> i64 {
        self.duration_ms.unwrap_or(DEFAULT_WAIT_MS).clamp(*WAIT_MS.start(), *WAIT_MS.end())
    }

    /// Whether a drag goes from its start to its end without anything in between.
    pub fn is_straight(&self) -> bool {
        self.strokes.as_ref().is_none_or(Vec::is_empty) && self.points.as_ref().is_none_or(|points| points.len() < 3)
    }

    /// Every stroke this action draws, from `strokes`, `points` or the start and end points.
    pub fn resolved_strokes(&self) -> Vec<Vec<Point2D>> {
        if let Some(strokes) = &self.strokes {
            let drawn: Vec<_> = strokes.iter().filter(|s| !s.is_empty()).cloned().collect();
            if !drawn.is_empty() {
                return drawn;
            }
        }
        if let Some(points) = self.points.as_ref().filter(|p| !p.is_empty()) {
            return vec![points.clone()];
        }
        match (self.start(), self.end()) {
            (Some(from), Some(to)) => vec![vec![from, to]],
            _ => Vec::new(),
        }
    }

    pub fn start(&self) -> Option<Point2D> {
        Some(Point2D::new(self.x?, self.y?))
    }

    pub fn end(&self) -> Option<Point2D> {
        Some(Point2D::new(self.to_x?, self.to_y?))
    }

    /// Where the action begins on the frame: its start, its first stroke vertex or its end.
    pub fn primary_point(&self) -> Option<Point2D> {
        self.start().or_else(|| self.resolved_strokes().first().and_then(|s| s.first().copied())).or_else(|| self.end())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryUpdate {
    /// "preference", "global", "task", or "vocabulary" for a word of the user's, which is the value.
    pub scope: String,
    pub key: String,
    pub value: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TokenUsage {
    pub input_tokens: u64,
    pub cached_input_tokens: u64,
    /// New ones that were put into the cache, where the service counts them apart from `input_tokens`.
    pub written_input_tokens: u64,
    pub output_tokens: u64,
    pub estimated_cost_usd: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelDecision {
    pub task_title: Option<String>,
    pub spoken_reply: String,
    pub status_label: String,
    pub actions: Vec<DesktopAction>,
    pub annotations: Vec<ScreenAnnotation>,
    pub memory_updates: Vec<MemoryUpdate>,
    /// The result of the actions has to be seen first.
    pub needs_verification: bool,
    /// Nothing is left to do after the actions. If they also need verification, the engine checks by itself
    /// that they took effect, and asks again only if it cannot tell.
    pub done: bool,
    /// Words that are not on the screen yet and tell, once they are, that the actions did what was asked for: the
    /// title of a window or page that opens, or the label of something in it.
    pub shows: Option<String>,
    /// The model got no picture and cannot decide without it.
    pub needs_picture: bool,
    /// Set if an action could not be understood. It and everything after it is missing in `actions`.
    pub is_cut: bool,
    /// The screen that the model decided on, if it goes on looking while it decides. It can be a later one than it was
    /// asked about.
    pub seen: Option<Box<ScreenFrame>>,
    pub usage: Option<TokenUsage>,
}

impl Default for ModelDecision {
    fn default() -> Self {
        Self {
            task_title: None,
            spoken_reply: String::new(),
            status_label: "Working".into(),
            actions: Vec::new(),
            annotations: Vec::new(),
            memory_updates: Vec::new(),
            needs_verification: false,
            done: false,
            shows: None,
            needs_picture: false,
            is_cut: false,
            seen: None,
            usage: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ActionOutcome {
    pub action_id: String,
    pub kind: DesktopActionKind,
    /// What the model wanted with it, in its own words.
    pub reason: String,
    pub succeeded: bool,
    pub detail: String,
    pub duration_ms: f64,
    pub skipped_due_to_stale_frame: bool,
    pub cancelled: bool,
    /// Set on a failure the executor knows left the desktop unchanged, or left nothing about its input in
    /// doubt, so the model may observe and replan instead of the turn stopping.
    pub safe_to_replan: bool,
    /// How the model can go on in this turn. Later it no longer holds.
    pub advice: Option<&'static str>,
}

/// What an action did to the desktop, as far as anybody can tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    Done,
    /// It failed without a change, or without leaving one in doubt.
    Nothing,
    /// It was stopped or failed on the way. A click may have arrived all the same, and again could send something twice.
    Unknown,
}

impl ActionOutcome {
    pub fn effect(&self) -> Effect {
        let does_no_harm = self.kind.opens() || self.kind.scrolls() || self.kind == DesktopActionKind::Move;
        if self.succeeded {
            Effect::Done
        } else if !self.cancelled && (self.skipped_due_to_stale_frame || self.safe_to_replan || does_no_harm) {
            Effect::Nothing
        } else {
            Effect::Unknown
        }
    }

    fn new(action: &DesktopAction, succeeded: bool, detail: impl Into<String>) -> Self {
        Self {
            action_id: action.id.clone(),
            kind: action.kind,
            reason: action.reason.clone(),
            succeeded,
            detail: detail.into(),
            duration_ms: 0.0,
            skipped_due_to_stale_frame: false,
            cancelled: false,
            safe_to_replan: false,
            advice: None,
        }
    }

    pub fn success(action: &DesktopAction, detail: impl Into<String>) -> Self {
        Self::new(action, true, detail)
    }

    pub fn failure(action: &DesktopAction, detail: impl Into<String>) -> Self {
        Self::new(action, false, detail)
    }

    pub fn stale(action: &DesktopAction, detail: impl Into<String>) -> Self {
        Self { skipped_due_to_stale_frame: true, ..Self::failure(action, detail) }
    }

    pub fn cancelled(action: &DesktopAction) -> Self {
        Self { cancelled: true, ..Self::failure(action, "Cancelled") }
    }

    pub fn took(self, duration_ms: f64) -> Self {
        Self { duration_ms, ..self }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PendingConfirmation {
    pub id: String,
    pub subject: ConfirmationSubject,
}

/// What the user is asked to allow.
#[derive(Debug, Clone, PartialEq)]
pub enum ConfirmationSubject {
    /// A risky action.
    Action { action: DesktopAction, risk_reason: String, target_app: String },
    /// The turn has used up its steps, and goes on with `count` more.
    MoreSteps { count: usize, reason: String },
}

#[derive(Debug, Clone, PartialEq)]
pub enum AssistantState {
    Idle,
    Listening { partial_transcript: String },
    Thinking { label: String },
    Acting { label: String },
    Verifying,
    AwaitingConfirmation(PendingConfirmation),
    Error(String),
}

impl AssistantState {
    pub fn label(&self) -> String {
        let or = |text: &str, fallback: &str| if text.is_empty() { fallback.to_owned() } else { text.to_owned() };
        match self {
            Self::Idle => "Skyplane".into(),
            Self::Listening { partial_transcript } => or(partial_transcript, "Listening..."),
            Self::Thinking { label } => or(label, "Thinking..."),
            Self::Acting { label } => or(label, "Acting..."),
            Self::Verifying => "Verifying...".into(),
            Self::AwaitingConfirmation(pending) => match &pending.subject {
                ConfirmationSubject::Action { action, .. } => format!("Confirm: {}", action.kind.as_str()),
                ConfirmationSubject::MoreSteps { .. } => "Confirm: more steps".into(),
            },
            Self::Error(message) => format!("Error: {message}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ConversationMessage {
    /// "user", "assistant" or "system".
    pub role: String,
    pub text: String,
    /// Seconds since the Unix epoch.
    pub timestamp: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// To do what the user asked for.
    Task,
    /// To look in the background and only tell something.
    Look,
}

/// Everything a model provider needs to decide the next step.
#[derive(Debug, Clone)]
pub struct TurnContext {
    pub turn_id: String,
    pub purpose: Purpose,
    pub task_id: i64,
    pub task_title: String,
    pub user_instruction: String,
    pub frame: ScreenFrame,
    pub recent_history: Vec<ConversationMessage>,
    pub memory_context: String,
    pub previous_outcomes: Vec<ActionOutcome>,
    pub step_index: usize,
    pub max_steps: usize,
    pub display_changed_since_last_step: bool,
    /// How long after the turn's last action the frame was captured. `None` before the first one.
    pub ms_since_last_action: Option<f64>,
    /// The model gets no picture, since the summary describes the window. It can ask for one.
    pub leaves_out_picture: bool,
    /// For a model that goes on looking while it decides. `None` if there is only the one frame.
    pub live: Option<LiveScreen>,
}

impl TurnContext {
    /// A question of its own, which belongs to no task and may take one step.
    pub fn new(instruction: impl Into<String>, frame: ScreenFrame) -> Self {
        Self {
            turn_id: new_id(),
            purpose: Purpose::Task,
            task_id: 0,
            task_title: String::new(),
            user_instruction: instruction.into(),
            frame,
            recent_history: Vec::new(),
            memory_context: String::new(),
            previous_outcomes: Vec::new(),
            step_index: 0,
            max_steps: 1,
            display_changed_since_last_step: false,
            ms_since_last_action: None,
            leaves_out_picture: false,
            live: None,
        }
    }

    /// The picture that goes with the question. Empty if there is none.
    pub fn picture(&self) -> Arc<[u8]> {
        if self.leaves_out_picture { Arc::default() } else { self.frame.jpeg.clone() }
    }
}

#[derive(Debug, Clone)]
pub enum TurnEvent {
    StateChanged(AssistantState),
    ModelDecision(ModelDecision),
    ActionStarted { action: DesktopAction, screen_point: Option<Point2D> },
    ActionCompleted(ActionOutcome),
    AnnotationsUpdated { annotations: Vec<ScreenAnnotation>, display: DisplayDescriptor, image_size: (u32, u32) },
    StaleFrameDetected,
    SpokenOutput(String),
    Interrupted,
    ConfirmationRequired(PendingConfirmation),
}
