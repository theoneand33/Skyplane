use super::x11::{Set, Stroke, X11};
use crate::Failure;
use async_trait::async_trait;
use cg_bench::report::percentile;
use cg_core::capabilities::{AuthMode, ProviderCapabilities, ProviderHealth};
use cg_core::coordinates::ImageMapping;
use cg_core::engine::{EngineConfig, TurnEngine};
use cg_core::key_chord::Modifier;
use cg_core::memory::MemoryStore;
use cg_core::models::{DesktopAction, DesktopActionKind as Kind, ModelDecision, TurnContext};
use cg_core::ports::{ChunkHandler, ModelProvider, ProviderError, ScreenCapture, Sharing};
use cg_desktop::paused::PausedApps;
use cg_desktop::session::SharedDesktop;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use tokio::time::sleep;
use tokio_util::sync::CancellationToken;

/// What the fields of the window do with Ctrl+A. Not every window has all of them.
const FIELDS: [(&str, &str); 13] = [
    ("First", "one line"),
    ("Second", "another one"),
    ("Area", "several lines"),
    ("Long", "50 000 letters"),
    ("Editable", "a part of a page that can be edited"),
    ("Busy", "the application does nothing else for 150 ms"),
    ("Late30", "selects by itself, 30 ms later"),
    ("Late100", "the same after 100 ms"),
    ("Late200", "the same after 200 ms"),
    ("Kept", "all selected by the click already, and again 100 ms after Ctrl+A"),
    ("Moves", "gives the keyboard to Second instead"),
    ("MovesLate", "selects at once, and gives the keyboard to Second 100 ms later"),
    ("Opens", "opens a dialog with a field instead"),
];
const TEXT: &str = "new words from the model";
/// The keys to which the window tells what is in its fields, and puts all back.
const TELL: u32 = 0xffc6;
const RESET: u32 = 0xffc7;
const TITLE: &str = "Replace";
const LIMIT: Duration = Duration::from_secs(3);
/// By then the slowest field has selected its text.
const END: Duration = Duration::from_millis(250);

/// Gives one answer with all actions, then says that it is done.
#[derive(Default)]
struct Model {
    answer: Mutex<Vec<DesktopAction>>,
    asked: AtomicUsize,
}

/// How the text gets into the field.
#[derive(Debug, Clone, Copy, PartialEq, clap::ValueEnum)]
pub enum Way {
    /// By keys, after the usual pause.
    Pause,
    /// By keys, once the field tells that all of it is selected.
    Poll,
    /// Without keys, where the field takes it.
    Set,
}

/// What became of the runs in a field.
#[derive(Default)]
struct Seen {
    /// From "select all", or from what came in its place, to the first letter and to the last.
    pauses: Vec<f64>,
    done: Vec<f64>,
    /// How many texts went to the field itself, and in how many runs that was tried in vain.
    set: usize,
    in_vain: usize,
    /// How often the application heard of the new text through each of its events.
    heard: BTreeMap<String, usize>,
    turns: Vec<f64>,
    right: usize,
    /// The engine saw that something was wrong, and typed nothing.
    held_back: usize,
    /// The engine stopped in the middle and said so: the right field holds the beginning, and no other changed.
    cut: Vec<String>,
    /// What the fields held instead, with the name of each that changed.
    wrong: Vec<String>,
    undone: Undone,
}

/// What became of "undo that", which is said after each text that is right.
#[derive(Default)]
struct Undone {
    /// All fields were as before the text.
    right: usize,
    wrong: Vec<String>,
    /// In how many runs the model had to look, which takes no time here.
    asked: usize,
    /// From the first key or the text to the end of the last.
    done: Vec<f64>,
    turns: Vec<f64>,
}

/// In all fields, or `only` in some.
pub async fn replace(runs: usize, only: &[String], ways: &[Way]) -> Result<(), Failure> {
    let fields: Vec<_> = FIELDS.iter().filter(|(field, _)| only.is_empty() || only.iter().any(|name| name == field)).collect();
    let desk = X11::open()?;
    let desktop = Arc::new(SharedDesktop::new(desk.clone(), PausedApps::default()));
    desktop.start().await?;
    // The first look wakes Chromium.
    desktop.fresh_frame().await?;
    sleep(Duration::from_secs(1)).await;
    let model = Arc::new(Model::default());
    let engine = |way: &Way| {
        let (types_over_once_selected, sets_text) = (*way == Way::Poll, *way == Way::Set);
        let config = EngineConfig { types_over_once_selected, sets_text, ..EngineConfig::default() };
        let memory = Arc::new(MemoryStore::in_memory()?);
        Ok::<_, Failure>(TurnEngine::new(model.clone(), desktop.clone(), desktop.clone(), memory, config))
    };
    let engines = ways.iter().map(engine).collect::<Result<Vec<_>, _>>()?;
    println!("load {}", crate::load()?);
    println!(
        "{runs} runs each way. right, held back, cut short, wrong; set, set in vain; median ms from \"select all\" to the first letter \
         and to the last, and of the turn. After \"undo that\": right, wrong, model asked; median ms of the input and of the turn"
    );
    let mut seen: Vec<Vec<Seen>> = fields.iter().map(|_| ways.iter().map(|_| Seen::default()).collect()).collect();
    for round in 0..runs {
        for ((field, _), seen) in fields.iter().zip(&mut seen) {
            // Each way comes first equally often.
            for turn in 0..ways.len() {
                let way = (round + turn) % ways.len();
                run(field, &engines[way], &model, &desk, &desktop, &mut seen[way]).await?;
            }
        }
    }
    for ((field, about), seen) in fields.iter().zip(&seen) {
        for (way, seen) in ways.iter().zip(seen) {
            let name = format!("{way:?}").to_lowercase();
            let Seen { pauses, done, set, in_vain, heard, turns, right, held_back, cut, wrong, undone } = seen;
            if turns.is_empty() {
                println!("{field:<9}{name:<6}is not in this window");
                continue;
            }
            let [pause, done, turn] = [pauses, done, turns].map(|times| percentile(times, 0.5));
            println!(
                "{field:<9}{name:<6}{right:>4}{held_back:>4}{:>4}{:>4}{set:>4}{in_vain:>4}{pause:>8.0}{done:>8.0}{turn:>8.0}  {about}. Heard: {heard:?}",
                cut.len(),
                wrong.len()
            );
            let [done, turn] = [&undone.done, &undone.turns].map(|times| percentile(times, 0.5));
            let Undone { right, wrong: not_undone, asked, .. } = undone;
            println!("{:<15}undone {right:>4}{:>4}{asked:>4}{done:>8.0}{turn:>8.0}", "", not_undone.len());
            for example in [cut.first(), wrong.first(), not_undone.first()].into_iter().flatten() {
                println!("{:<15}such as {example}", "");
            }
        }
    }
    println!("load {}", crate::load()?);
    Ok(())
}

async fn run(
    field: &str,
    engine: &TurnEngine,
    model: &Model,
    desk: &X11,
    desktop: &SharedDesktop,
    seen: &mut Seen,
) -> Result<(), Failure> {
    desk.press(RESET)?;
    title(desk, |title| title == TITLE).await?;
    // The outline of an application can be behind its window.
    let mut frame = desktop.fresh_frame().await?;
    let place = |frame: &cg_core::models::ScreenFrame| {
        let named = frame.controls.iter().flat_map(|controls| &controls.named);
        named.filter(|control| control.label == field).find_map(|control| control.place)
    };
    for _ in 0..3 {
        if place(&frame).is_some() {
            break;
        }
        sleep(END).await;
        frame = desktop.fresh_frame().await?;
    }
    let Some(place) = place(&frame) else { return Ok(()) };
    let (image_width, image_height, display) = (frame.image_width, frame.image_height, &frame.display);
    let place = ImageMapping { image_width, image_height, display }.rect_from_screen(place);
    let at = place.ok_or("The field is not on the screen.")?.center();
    *lock(&model.answer) = vec![
        DesktopAction { x: Some(at.x), y: Some(at.y), ..DesktopAction::new(Kind::Click) },
        DesktopAction {
            key: Some("a".into()),
            modifiers: vec![Modifier::MAIN_NAME.into()],
            ..DesktopAction::new(Kind::PressKey)
        },
        DesktopAction { text: Some(TEXT.into()), ..DesktopAction::new(Kind::TypeText) },
    ];
    desk.strokes();
    desk.set();
    let started = Instant::now();
    let result = engine.submit("Carry out the next part of the measurement").await;
    let took = started.elapsed();
    let (strokes, set) = (desk.strokes(), desk.set());
    sleep(END).await;
    desk.press(TELL)?;
    let told = title(desk, |title| title.starts_with(&format!("{TITLE} "))).await?;
    let changed = told.trim_start_matches(TITLE).trim();
    seen.turns.push(took.as_secs_f64() * 1_000.0);
    let is_set = set.iter().any(|set| set.is_there);
    (seen.set, seen.in_vain) = (seen.set + usize::from(is_set), seen.in_vain + usize::from(!is_set && !set.is_empty()));
    if is_set {
        seen.pauses.push(0.0);
    } else {
        seen.pauses.extend(pause(&strokes));
    }
    let has_typed = result.outcomes.iter().any(|outcome| outcome.succeeded && outcome.kind == Kind::TypeText);
    if has_typed {
        seen.done.extend(done(&strokes, &set));
    }
    let mut changed_to: HashMap<String, String> = serde_json::from_str(changed)?;
    for event in changed_to.remove("*").unwrap_or_default().split_whitespace() {
        *seen.heard.entry(event.to_owned()).or_default() += 1;
    }
    let only = changed_to.get(field).filter(|_| changed_to.len() == 1);
    if only.is_some_and(|text| text == TEXT) {
        seen.right += 1;
        undo(engine, model, desk, &mut seen.undone).await?;
    } else if changed_to.is_empty() && !has_typed {
        seen.held_back += 1;
    } else if !has_typed && only.is_some_and(|text| TEXT.starts_with(text.as_str())) {
        seen.cut.push(changed.to_owned());
    } else {
        seen.wrong.push(changed.to_owned());
    }
    Ok(())
}

/// Says "undo that" after a text, and looks at what is in the fields then.
async fn undo(engine: &TurnEngine, model: &Model, desk: &X11, undone: &mut Undone) -> Result<(), Failure> {
    // The window has just changed its title. A frame from the middle of that does not tell which field has the keyboard, and
    // the engine takes one that is up to 250 ms old.
    sleep(END * 2).await;
    desk.strokes();
    desk.set();
    let asked = model.asked.load(Ordering::Relaxed);
    let started = Instant::now();
    engine.submit("undo that").await;
    undone.turns.push(started.elapsed().as_secs_f64() * 1_000.0);
    undone.asked += usize::from(model.asked.load(Ordering::Relaxed) > asked);
    undone.done.extend(done(&desk.strokes(), &desk.set()));
    sleep(END).await;
    desk.press(TELL)?;
    // The title told of the text before.
    sleep(END).await;
    let told = title(desk, |title| title.starts_with(&format!("{TITLE} "))).await?;
    let changed = told.trim_start_matches(TITLE).trim();
    if changed == "{}" {
        undone.right += 1;
    } else {
        undone.wrong.push(changed.to_owned());
    }
    Ok(())
}

/// The time from the release of Ctrl to the next key.
fn pause(strokes: &[Stroke]) -> Option<f64> {
    let released = strokes.iter().position(|stroke| stroke.is_control && !stroke.pressed)?;
    let next = strokes[released..].iter().find(|stroke| stroke.pressed)?;
    Some(next.at_ms - strokes[released].at_ms)
}

/// The time from the first key or text to the end of the last.
fn done(strokes: &[Stroke], set: &[Set]) -> Option<f64> {
    let from = strokes.iter().map(|stroke| stroke.at_ms).chain(set.iter().map(|set| set.from_ms)).reduce(f64::min)?;
    let to = strokes.iter().map(|stroke| stroke.at_ms).chain(set.iter().map(|set| set.to_ms)).reduce(f64::max)?;
    Some(to - from)
}

/// The title of the window in front, once it is right.
async fn title(desk: &X11, is_right: impl Fn(&str) -> bool) -> Result<String, Failure> {
    let started = Instant::now();
    loop {
        let title = desk.title();
        if is_right(&title) {
            return Ok(title);
        }
        if started.elapsed() > LIMIT {
            return Err(format!("The window does not answer. It is called {title:?}.").into());
        }
        sleep(Duration::from_millis(10)).await;
    }
}

#[async_trait]
impl ModelProvider for Model {
    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities::new("bench", "Bench", AuthMode::SubscriptionCli)
    }

    async fn health_check(&self) -> ProviderHealth {
        ProviderHealth::new(self.capabilities(), Ok(String::new()))
    }

    async fn decide(&self, _: &TurnContext, _: ChunkHandler<'_>, _: &CancellationToken) -> Result<ModelDecision, ProviderError> {
        self.asked.fetch_add(1, Ordering::Relaxed);
        let actions = std::mem::take(&mut *lock(&self.answer));
        Ok(ModelDecision { needs_verification: !actions.is_empty(), actions, done: true, ..Default::default() })
    }
}

fn lock<T>(value: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}
