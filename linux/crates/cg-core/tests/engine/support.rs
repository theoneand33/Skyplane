use async_trait::async_trait;
use cg_core::capabilities::{AuthMode, ProviderCapabilities, ProviderHealth};
use cg_core::clock::monotonic_ms;
use cg_core::controls::{Control, Controls};
use cg_core::desktop_control::DesktopControl;
use cg_core::engine::{EngineConfig, TurnEngine, TurnResult};
use cg_core::memory::{MemoryStore, TaskState};
use cg_core::models::*;
use cg_core::ports::*;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

pub fn ms(value: u64) -> Duration {
    Duration::from_millis(value)
}

pub fn display() -> DisplayDescriptor {
    DisplayDescriptor { id: 1, bounds: Rect2D::new(0.0, 0.0, 1440.0, 900.0), scale_factor: 2.0 }
}

/// A new frame of a text editor.
pub fn frame(sequence: u64) -> ScreenFrame {
    ScreenFrame {
        sequence,
        monotonic_ms: monotonic_ms(),
        display: display(),
        image_width: 1440,
        image_height: 900,
        jpeg: Arc::from([0xFF, 0xD8, 0xFF, 0xD9]),
        frontmost_app: "KWrite".into(),
        frontmost_app_id: "org.kde.kwrite".into(),
        window_title: "Draft".into(),
        ax_summary: "[0] Button \"Save\"".into(),
        ..ScreenFrame::default()
    }
}

pub fn control(role: &str, label: &str, x: f64, y: f64) -> Control {
    let place = Some(Rect2D::new(x, y, 80.0, 24.0));
    Control { role: role.into(), label: label.into(), place, is_reachable: true, is_on: None }
}

/// A frame of a window with these controls, which fills the screen.
pub fn with_controls(named: Vec<Control>) -> ScreenFrame {
    ScreenFrame {
        controls: Some(Arc::new(Controls {
            window: display().bounds,
            named,
            unread: 0,
            page: None,
            scroll_areas: Vec::new(),
            shows_web: false,
        })),
        ..frame(1)
    }
}

/// The same screen, but the window has `unread` more parts.
pub fn partly_read(mut screen: ScreenFrame, unread: usize) -> ScreenFrame {
    screen.controls = screen.controls.map(|controls| Arc::new(Controls { unread, ..Controls::clone(&controls) }));
    screen
}

/// A field at (x, y) that has the keyboard.
pub fn field(name: &str, x: f64, y: f64) -> Option<Field> {
    Some(Field {
        id: name.into(),
        place: Some(Rect2D::new(x, y, 80.0, 24.0)),
        text: Some(String::new()),
        is_selected: false,
        can_be_set: false,
    })
}

/// A window with a search field, a second field and a button, in which `focused` has the keyboard.
pub fn form(focused: Option<Field>) -> ScreenFrame {
    let named = vec![
        control("entry", "Search", 100.0, 100.0),
        control("entry", "City", 300.0, 100.0),
        control("push button", "Go", 500.0, 100.0),
    ];
    ScreenFrame { ground: Some(Ground { window: "1".into(), popups: 0, lists: 0, field: focused }), ..with_controls(named) }
}

pub fn in_app(name: &str, id: &str) -> ScreenFrame {
    ScreenFrame { frontmost_app: name.into(), frontmost_app_id: id.into(), ..frame(1) }
}

pub fn aged(age_ms: f64, frame: ScreenFrame) -> ScreenFrame {
    ScreenFrame { monotonic_ms: monotonic_ms() - age_ms, ..frame }
}

pub fn click(x: f64, y: f64) -> DesktopAction {
    DesktopAction { x: Some(x), y: Some(y), ..DesktopAction::new(DesktopActionKind::Click) }
}

pub fn type_text(text: &str) -> DesktopAction {
    DesktopAction { text: Some(text.into()), ..DesktopAction::new(DesktopActionKind::TypeText) }
}

pub fn press(key: &str, modifiers: &[&str]) -> DesktopAction {
    DesktopAction {
        key: Some(key.into()),
        modifiers: modifiers.iter().map(|m| (*m).into()).collect(),
        ..DesktopAction::new(DesktopActionKind::PressKey)
    }
}

pub fn open_app(name: &str) -> DesktopAction {
    DesktopAction { app_name: Some(name.into()), ..DesktopAction::new(DesktopActionKind::OpenApp) }
}

pub fn wait(duration_ms: i64) -> DesktopAction {
    DesktopAction { duration_ms: Some(duration_ms), ..DesktopAction::new(DesktopActionKind::Wait) }
}

pub fn script(source: &str) -> DesktopAction {
    DesktopAction { text: Some(source.into()), ..DesktopAction::new(DesktopActionKind::RunScript) }
}

pub fn scroll() -> DesktopAction {
    DesktopAction { delta_y: Some(-300.0), ..DesktopAction { kind: DesktopActionKind::Scroll, ..click(400.0, 400.0) } }
}

pub fn finish() -> DesktopAction {
    DesktopAction::new(DesktopActionKind::Finish)
}

/// The model considers the instruction done after `actions`.
pub fn done(actions: Vec<DesktopAction>) -> ModelDecision {
    ModelDecision { actions, done: true, ..Default::default() }
}

/// The model wants to see the result of `actions` before it goes on.
pub fn check(actions: Vec<DesktopAction>) -> ModelDecision {
    ModelDecision { actions, needs_verification: true, ..Default::default() }
}

pub fn say(reply: &str, decision: ModelDecision) -> ModelDecision {
    ModelDecision { spoken_reply: reply.into(), ..decision }
}

// Screen

type Capture = Result<ScreenFrame, CaptureError>;

/// Shows one frame, captured anew at every call, unless captures were scripted.
pub struct Screen {
    now: Mutex<ScreenFrame>,
    pub latest: Mutex<VecDeque<Capture>>,
    pub fresh: Mutex<VecDeque<Capture>>,
    pub fresh_calls: Mutex<usize>,
    /// What the field with the keyboard tells one time after the other, and the last of it from then on.
    pub selections: Mutex<VecDeque<Option<Selection>>>,
}

impl Screen {
    pub fn change(&self, change: impl FnOnce(&mut ScreenFrame)) {
        change(&mut self.now.lock().unwrap());
    }

    fn capture(&self) -> ScreenFrame {
        let mut now = self.now.lock().unwrap();
        now.sequence += 1;
        now.monotonic_ms = monotonic_ms();
        now.clone()
    }
}

#[async_trait]
impl ScreenCapture for Screen {
    async fn latest_frame(&self) -> Capture {
        let scripted = self.latest.lock().unwrap().pop_front();
        scripted.unwrap_or_else(|| Ok(self.capture()))
    }

    async fn fresh_frame(&self) -> Capture {
        *self.fresh_calls.lock().unwrap() += 1;
        let scripted = self.fresh.lock().unwrap().pop_front();
        scripted.unwrap_or_else(|| Ok(self.capture()))
    }

    async fn selection(&self) -> Option<Selection> {
        let mut told = self.selections.lock().unwrap();
        if told.len() > 1 { told.pop_front()? } else { told.front()?.clone() }
    }
}

// Desktop

type Effect = Box<dyn Fn(&DesktopAction, &mut ScreenFrame) + Send + Sync>;
type Outcome = Box<dyn Fn(&DesktopAction) -> Result<ActionOutcome, DesktopError> + Send + Sync>;

/// Records what it was told to do. `effect` changes the screen in response.
pub struct Desktop {
    screen: Arc<Screen>,
    effect: Effect,
    outcome: Outcome,
    /// How long the pointer takes to its target; `None` when it does not move.
    glide: Option<Duration>,
    /// The action whose target the pointer is on.
    pointed_for: Mutex<Option<String>>,
    pub log: Mutex<Vec<String>>,
    pub executed: Mutex<Vec<(DesktopAction, ScreenFrame)>>,
    /// Every character that reached the desktop.
    pub typed: Mutex<String>,
    pub released: Mutex<usize>,
    /// Whether a field takes a text without the keyboard, and what each got that way or was offered.
    pub takes_texts: AtomicBool,
    pub offered: Mutex<Vec<String>>,
    pub downloads: Mutex<Vec<Download>>,
    installed: fn(&str) -> Installed,
    can: fn(DesktopControl) -> bool,
    launch: Duration,
    pub pointer: Mutex<Option<Point2D>>,
}

impl Desktop {
    pub fn kinds(&self) -> Vec<DesktopActionKind> {
        self.executed.lock().unwrap().iter().map(|(action, _)| action.kind).collect()
    }

    pub fn count(&self, kind: DesktopActionKind) -> usize {
        self.kinds().into_iter().filter(|k| *k == kind).count()
    }

    pub fn log(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }

    /// The applications and addresses it was told to open.
    pub fn opened(&self) -> Vec<String> {
        self.executed.lock().unwrap().iter().filter_map(|(action, _)| action.app_name.clone()).collect()
    }

    /// The windows that it was told to go back to.
    pub fn went_back(&self) -> Vec<String> {
        self.log().iter().filter_map(|line| line.strip_prefix("back:")).map(str::to_owned).collect()
    }

    pub fn typed(&self) -> String {
        self.typed.lock().unwrap().clone()
    }

    fn note(&self, line: String) {
        self.log.lock().unwrap().push(line);
    }
}

#[async_trait]
impl DesktopExecutor for Desktop {
    async fn execute(
        &self,
        action: &DesktopAction,
        frame: &ScreenFrame,
        cancel: &CancellationToken,
    ) -> Result<ActionOutcome, DesktopError> {
        self.note(format!("execute:{}", action.kind.as_str()));
        self.executed.lock().unwrap().push((action.clone(), frame.clone()));
        if action.kind == DesktopActionKind::TypeText {
            self.typed.lock().unwrap().push_str(action.text.as_deref().unwrap_or_default());
        }
        if action.kind == DesktopActionKind::Wait {
            let pause = ms(action.duration_ms.unwrap_or(0) as u64);
            if cancel.run_until_cancelled(tokio::time::sleep(pause)).await.is_none() {
                return Err(DesktopError::Cancelled);
            }
        }
        if action.kind == DesktopActionKind::OpenApp
            && cancel.run_until_cancelled(tokio::time::sleep(self.launch)).await.is_none()
        {
            return Err(DesktopError::Cancelled);
        }
        self.screen.change(|now| (self.effect)(action, now));
        (self.outcome)(action)
    }

    /// The application in front stands for its window.
    async fn way_back(&self, action: &DesktopAction) -> Option<WayBack> {
        let window = self.screen.capture().frontmost_app;
        let opened = action.app_name.clone()?;
        (!window.is_empty()).then_some(WayBack { window, opened })
    }

    async fn go_back(&self, way: &WayBack) {
        self.note(format!("back:{}", way.window));
        self.screen.change(|now| now.frontmost_app = way.window.clone());
    }

    async fn installed(&self, name: &str) -> Installed {
        (self.installed)(name)
    }

    async fn can(&self, control: DesktopControl) -> bool {
        (self.can)(control)
    }

    async fn downloads(&self) -> Vec<Download> {
        self.downloads.lock().unwrap().clone()
    }

    fn pointer(&self) -> Option<Point2D> {
        *self.pointer.lock().unwrap()
    }

    async fn release_all_held_inputs(&self) {
        *self.released.lock().unwrap() += 1;
    }

    async fn prepare_pointer(
        &self,
        action: &DesktopAction,
        _frame: &ScreenFrame,
        cancel: &CancellationToken,
    ) -> Result<bool, DesktopError> {
        let Some(glide) = self.glide else { return Ok(false) };
        if self.pointed_for.lock().unwrap().as_ref() == Some(&action.id) {
            return Ok(true);
        }
        *self.pointed_for.lock().unwrap() = None;
        self.note(format!("glide:{}", action.kind.as_str()));
        if cancel.run_until_cancelled(tokio::time::sleep(glide)).await.is_none() {
            self.note("glide-cancelled".into());
            return Err(DesktopError::Cancelled);
        }
        self.note("arrived".into());
        *self.pointed_for.lock().unwrap() = Some(action.id.clone());
        Ok(true)
    }

    async fn type_pieces(
        &self,
        mut pieces: Pieces,
        _: &ScreenFrame,
        cancel: &CancellationToken,
    ) -> (usize, Result<(), DesktopError>) {
        let mut all = String::new();
        let end = loop {
            match cancel.run_until_cancelled(pieces.recv()).await {
                Some(Some(piece)) => {
                    self.typed.lock().unwrap().push_str(&piece);
                    all.push_str(&piece);
                }
                Some(None) => break Ok(()),
                None => break Err(DesktopError::Cancelled),
            }
        };
        if !all.is_empty() {
            let action = type_text(&all);
            self.executed.lock().unwrap().push((action.clone(), self.screen.capture()));
            self.screen.change(|now| (self.effect)(&action, now));
        }
        (all.chars().count(), end)
    }

    async fn replace_text(&self, text: &str, only_over: Option<&str>, frame: &ScreenFrame) -> Option<String> {
        let held = frame.ground.as_ref()?.field.as_ref()?.text.as_deref();
        if only_over.is_some_and(|expected| held != Some(expected)) {
            return None;
        }
        self.offered.lock().unwrap().push(text.into());
        self.note("replace".into());
        let mut old = None;
        if self.takes_texts.load(Ordering::Relaxed) {
            self.screen.change(|now| {
                if let Some(field) = now.ground.as_mut().and_then(|ground| ground.field.as_mut()) {
                    old = field.text.replace(text.into());
                }
            });
        }
        old
    }

    fn scrolls_short(&self) -> bool {
        true
    }

    fn left_out(&self, text: &str) -> String {
        text.chars().filter(|c| *c == '😀').collect()
    }
}

// Model

type Answer = Box<dyn Fn(&TurnContext) -> Result<ModelDecision, ProviderError> + Send + Sync>;

/// Answers through a function of what it is shown.
pub struct Model {
    answer: Answer,
    delay: Duration,
    /// Reports the decision's parts first, then takes `delay` to return it.
    streams: bool,
    /// What it writes of its first answer, each part after a pause.
    parts: Mutex<Vec<(Duration, DecisionChunk)>>,
    auth_mode: AuthMode,
    takes_small_steps: bool,
    pub contexts: Mutex<Vec<TurnContext>>,
    pub completed: Mutex<usize>,
}

impl Model {
    pub fn answering(answer: impl Fn(&TurnContext) -> Result<ModelDecision, ProviderError> + Send + Sync + 'static) -> Self {
        Self {
            answer: Box::new(answer),
            delay: Duration::ZERO,
            streams: false,
            parts: Mutex::default(),
            auth_mode: AuthMode::SubscriptionCli,
            takes_small_steps: false,
            contexts: Mutex::default(),
            completed: Mutex::default(),
        }
    }

    /// Gives these decisions in order and repeats the last one.
    pub fn script(decisions: Vec<ModelDecision>) -> Self {
        let next = Mutex::new(0);
        Self::answering(move |_| {
            let mut next = next.lock().unwrap();
            let decision = decisions[(*next).min(decisions.len() - 1)].clone();
            *next += 1;
            Ok(decision)
        })
    }

    pub fn delay(self, delay: Duration) -> Self {
        Self { delay, ..self }
    }

    pub fn streaming(self) -> Self {
        Self { streams: true, ..self }
    }

    /// Writes these parts before it gives its first answer.
    pub fn writing(self, parts: Vec<(Duration, DecisionChunk)>) -> Self {
        Self { parts: Mutex::new(parts), ..self }
    }

    pub fn with_small_steps(self) -> Self {
        Self { takes_small_steps: true, ..self }
    }

    pub fn with_api_key(self) -> Self {
        Self { auth_mode: AuthMode::ApiKey, ..self }
    }

    pub fn calls(&self) -> usize {
        self.contexts.lock().unwrap().len()
    }
}

#[async_trait]
impl ModelProvider for Model {
    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities {
            default_model: "scripted".into(),
            available_models: vec!["scripted".into()],
            takes_small_steps: self.takes_small_steps,
            ..ProviderCapabilities::new("test", "Test", self.auth_mode)
        }
    }

    async fn health_check(&self) -> ProviderHealth {
        ProviderHealth::new(self.capabilities(), Ok(String::new()))
    }

    async fn decide(
        &self,
        context: &TurnContext,
        on_chunk: ChunkHandler<'_>,
        cancel: &CancellationToken,
    ) -> Result<ModelDecision, ProviderError> {
        self.contexts.lock().unwrap().push(context.clone());
        let answer = (self.answer)(context);
        if let (true, Ok(decision)) = (self.streams, &answer) {
            on_chunk(DecisionChunk::StatusLabel(decision.status_label.clone()));
            for annotation in &decision.annotations {
                on_chunk(DecisionChunk::Annotation(annotation.clone()));
            }
            for (index, action) in decision.actions.iter().enumerate() {
                on_chunk(DecisionChunk::Action { action: action.clone(), index });
            }
        }
        let parts = std::mem::take(&mut *self.parts.lock().unwrap());
        for (pause, part) in parts {
            if cancel.run_until_cancelled(tokio::time::sleep(pause)).await.is_none() {
                return Err(ProviderError::Cancelled);
            }
            on_chunk(part);
        }
        if cancel.run_until_cancelled(tokio::time::sleep(self.delay)).await.is_none() {
            return Err(ProviderError::Cancelled);
        }
        *self.completed.lock().unwrap() += 1;
        answer
    }
}

// All together

pub struct World {
    pub engine: Arc<TurnEngine>,
    pub model: Arc<Model>,
    pub screen: Arc<Screen>,
    pub desktop: Arc<Desktop>,
    pub memory: Arc<MemoryStore>,
}

pub struct Setup {
    model: Model,
    frame: ScreenFrame,
    effect: Effect,
    outcome: Outcome,
    glide: Option<Duration>,
    installed: fn(&str) -> Installed,
    can: fn(DesktopControl) -> bool,
    launch: Duration,
    pub config: EngineConfig,
}

pub fn world(model: Model) -> Setup {
    Setup {
        model,
        frame: frame(1),
        effect: Box::new(|_, _| {}),
        outcome: Box::new(|action| Ok(ActionOutcome::success(action, "ok"))),
        glide: Some(Duration::ZERO),
        installed: |_| Installed::None,
        can: |_| false,
        launch: Duration::ZERO,
        config: EngineConfig { settle: Duration::ZERO, progress_poll: ms(5), ..EngineConfig::default() },
    }
}

impl Setup {
    pub fn showing(self, frame: ScreenFrame) -> Self {
        Self { frame, ..self }
    }

    pub fn on_action(self, effect: impl Fn(&DesktopAction, &mut ScreenFrame) + Send + Sync + 'static) -> Self {
        Self { effect: Box::new(effect), ..self }
    }

    pub fn outcome(
        self,
        outcome: impl Fn(&DesktopAction) -> Result<ActionOutcome, DesktopError> + Send + Sync + 'static,
    ) -> Self {
        Self { outcome: Box::new(outcome), ..self }
    }

    pub fn glide(self, glide: Option<Duration>) -> Self {
        Self { glide, ..self }
    }

    /// What the desktop says about the name of an application.
    pub fn installed(self, installed: fn(&str) -> Installed) -> Self {
        Self { installed, ..self }
    }

    /// What the desktop does when it is asked itself.
    pub fn can(self, can: fn(DesktopControl) -> bool) -> Self {
        Self { can, ..self }
    }

    /// Firefox, Notes and KeePass are there, and come to the front when they are opened.
    pub fn with_apps(self) -> Self {
        let installed = |name: &str| match name {
            "Firefox" | "Notes" => Installed::One(name.into()),
            "KeePass" => Installed::One("KeePassXC".into()),
            "Writer" => Installed::Unclear,
            _ => Installed::None,
        };
        self.installed(installed).on_action(|action, screen| {
            if let (DesktopActionKind::OpenApp, Some(name)) = (action.kind, &action.app_name) {
                screen.frontmost_app = name.clone();
            }
        })
    }

    /// How long an application takes to come to the front.
    pub fn launch(self, launch: Duration) -> Self {
        Self { launch, ..self }
    }

    /// How long the model takes for each answer.
    pub fn thinking(self, delay: Duration) -> Self {
        Self { model: self.model.delay(delay), ..self }
    }

    /// A model that is billed for each request, so it is not shown the screen between turns.
    pub fn with_api_key(self) -> Self {
        Self { model: self.model.with_api_key(), ..self }
    }

    pub fn max_steps(mut self, max_steps: usize) -> Self {
        self.config.max_steps = max_steps;
        self
    }

    pub fn config(mut self, change: impl FnOnce(&mut EngineConfig)) -> Self {
        change(&mut self.config);
        self
    }

    pub fn start(self) -> World {
        let memory = Arc::new(MemoryStore::in_memory().unwrap());
        let screen = Arc::new(Screen {
            now: Mutex::new(self.frame),
            latest: Mutex::default(),
            fresh: Mutex::default(),
            fresh_calls: Mutex::default(),
            selections: Mutex::default(),
        });
        let desktop = Arc::new(Desktop {
            screen: screen.clone(),
            effect: self.effect,
            outcome: self.outcome,
            glide: self.glide,
            pointed_for: Mutex::default(),
            log: Mutex::default(),
            executed: Mutex::default(),
            typed: Mutex::default(),
            released: Mutex::default(),
            takes_texts: AtomicBool::new(true),
            offered: Mutex::default(),
            downloads: Mutex::default(),
            installed: self.installed,
            can: self.can,
            launch: self.launch,
            pointer: Mutex::default(),
        });
        let model = Arc::new(self.model);
        let engine = TurnEngine::new(model.clone(), screen.clone(), desktop.clone(), memory.clone(), self.config);
        World { engine: Arc::new(engine), model, screen, desktop, memory }
    }

    pub async fn run(self, instruction: &str) -> (World, TurnResult) {
        let world = self.start();
        let result = world.engine.submit(instruction).await;
        (world, result)
    }
}

impl World {
    pub fn submit(&self, instruction: &str) -> tokio::task::JoinHandle<TurnResult> {
        let (engine, instruction) = (self.engine.clone(), instruction.to_owned());
        tokio::spawn(async move { engine.submit(&instruction).await })
    }

    pub fn task_state(&self, result: &TurnResult) -> TaskState {
        self.memory.task(result.task_id).unwrap().unwrap().state
    }

    /// The confirmation the engine waits for, once it does.
    pub async fn confirmation(&self) -> PendingConfirmation {
        let pending = || match self.engine.state() {
            AssistantState::AwaitingConfirmation(pending) => Some(pending),
            _ => None,
        };
        until(|| pending().is_some()).await;
        pending().unwrap()
    }

    /// Says no to the next confirmation, which has to be about more steps, and returns how the turn ended.
    pub async fn deny_more_steps(&self, turn: tokio::task::JoinHandle<TurnResult>) -> TurnResult {
        let pending = self.confirmation().await;
        assert!(matches!(pending.subject, ConfirmationSubject::MoreSteps { .. }), "{pending:?}");
        self.engine.respond_to_confirmation(&pending.id, false);
        turn.await.unwrap()
    }
}

/// The action that a confirmation is about.
pub fn asked_action(pending: &PendingConfirmation) -> &DesktopAction {
    let ConfirmationSubject::Action { action, .. } = &pending.subject else { panic!("{pending:?}") };
    action
}

pub async fn until(condition: impl Fn() -> bool) {
    let waited = tokio::time::timeout(Duration::from_secs(5), async {
        while !condition() {
            tokio::time::sleep(ms(2)).await;
        }
    });
    waited.await.expect("the condition never became true");
}
