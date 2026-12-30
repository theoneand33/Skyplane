//! What it brings to tell the real Claude Code only which controls changed. One conversation is up to twelve clicks in
//! one window: a made-up one, which opens and closes a dialog and menus and moves some of its parts or scrolls, or a real
//! one whose lists were read before. Every way gets the same steps, whatever the model answers, and each click is judged.
//! The picture has no labels, so only the list of controls tells where something is.

use crate::Failure;
use cg_bench::desk::outline;
use cg_bench::picture::Canvas;
use cg_bench::report::percentile;
use cg_bench::scene::{Cause, Part, Scene, part};
use cg_bench::script::SCALE;
use cg_core::capabilities::{ProviderCapabilities, ProviderHealth};
use cg_core::clock::monotonic_ms;
use cg_core::coordinates::ImageMapping;
use cg_core::models::{ActionOutcome, DesktopActionKind as Kind, DisplayDescriptor, Point2D, Rect2D};
use cg_core::models::{ScreenFrame, TurnContext, new_id};
use cg_core::ports::ModelProvider;
use cg_core::ports::ProviderError;
use cg_core::trace::{self, Stage};
use cg_desktop::capture::Picture;
use cg_providers::cli::claude::Claude;
use cg_providers::cli::{Agent, CliProvider, Program, Question, TextHandler};
use cg_providers::decision;
use cg_providers::prompt::{self, Controls, Known};
use clap::{Args, ValueEnum};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Size {
    /// 24 to 31 controls.
    Small,
    /// The same with a page of 190 links.
    Large,
    /// The same with a page of 760 links, of which 190 are in view. It scrolls before most clicks.
    Scrolled,
    /// The same with 380 links, each with a link "Open" next to it. Those are clicked.
    Rows,
}

/// See [`Controls`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Way {
    Whole,
    Changes,
    Moves,
    Ids,
}

impl From<Way> for Controls {
    fn from(way: Way) -> Self {
        match way {
            Way::Whole => Self::Whole,
            Way::Changes => Self::Changes,
            Way::Moves => Self::Moves,
            Way::Ids => Self::Ids,
        }
    }
}

#[derive(Args)]
pub struct Options {
    /// Conversations of each kind.
    #[arg(long, default_value_t = 3)]
    rounds: usize,
    #[arg(long, value_enum, value_delimiter = ',', default_value = "small,large,scrolled,rows")]
    windows: Vec<Size>,
    /// Folders with the lists of a real window after each action, in the order of their names. They take the place of
    /// the made-up windows.
    #[arg(long, value_delimiter = ',')]
    lists: Vec<PathBuf>,
    #[arg(long, value_enum, value_delimiter = ',', default_value = "whole,changes,moves,ids")]
    ways: Vec<Way>,
    /// Leaves out the picture, as the engine does if the list describes the window whole.
    #[arg(long)]
    no_picture: bool,
    #[arg(long)]
    model: Option<String>,
}

/// What each step clicks.
const SMALL: [&str; 12] = [
    "Bold",
    "Format",
    "Two columns",
    "Chapter 7",
    "Export",
    "Export now",
    "Chapter 12",
    "Italic",
    "Chapter 5",
    "Format",
    "Wide margins",
    "Print",
];
const LARGE: [&str; 12] = [
    "Bold",
    "Format",
    "Two columns",
    "Weather in Oslo",
    "Export",
    "Export now",
    "Weather in Oslo",
    "Italic",
    "Music in Lima",
    "Format",
    "Wide margins",
    "Trains in Quito",
];
const TOPICS: [&str; 10] = ["Weather", "Music", "Trains", "Food", "Sport", "Schools", "Hotels", "Museums", "Markets", "Parks"];
const CITIES: [&str; 19] = [
    "Oslo", "Lima", "Quito", "Cairo", "Paris", "Delhi", "Seoul", "Accra", "Turin", "Perth", "Dakar", "Hanoi", "Sofia", "Tunis",
    "Malmo", "Porto", "Osaka", "Izmir", "Leeds",
];
/// Before the seventh click one column of the large window moves, and before the ninth the whole page. In the small
/// window the chapters move before the eighth.
const COLUMN_MOVES_AT: usize = 6;
const CHAPTERS_MOVE_AT: usize = 7;
const PAGE_MOVES_AT: usize = 8;
/// More than half of the height of a link or a chapter, so that a click at the place before misses.
const MOVED_BY: f64 = 22.0;

/// How far the scrolled page moves before each click. The fifth time a line of 22 pixels comes in above it.
const SCROLLS: [f64; 12] = [0.0, -120.0, -200.0, 0.0, 22.0, -120.0, -160.0, 200.0, -120.0, -400.0, 160.0, -240.0];
const OPEN: &str = "Open";
/// The page in the window.
const VIEW: std::ops::Range<f64> = 180.0..940.0;

/// One click, and what the window shows before it. Places are in pixels of the picture.
struct Step {
    name: String,
    target: Rect2D,
    list: String,
    /// What to paint, with its brightness.
    shapes: Vec<(Rect2D, u8)>,
}

fn in_picture(place: Rect2D) -> Rect2D {
    Rect2D::new(place.x * SCALE, place.y * SCALE, place.width * SCALE, place.height * SCALE)
}

impl Size {
    fn steps(self) -> Vec<Step> {
        let mut scene = self.scene();
        let step = |step: usize| {
            self.prepare(&mut scene, step);
            let name = self.click(&scene, step);
            let shown = scene.parts.iter().filter(|part| part.is_shown);
            let shapes = shown.map(|part| (in_picture(part.place), if part.role == "dialog" { 245 } else { 160 })).collect();
            let display = display();
            let list = format!("[Open Apps] KWrite\n{}", outline(&scene, mapping(&display)));
            let place = scene.part(name).place;
            let opens = scene.parts.iter().filter(|part| part.name == OPEN && part.place.y == place.y && part.place.x > place.x);
            let open = opens.map(|part| part.place).min_by(|a, b| a.x.total_cmp(&b.x));
            let (name_told, target) = match open {
                Some(open) if self == Self::Rows => (format!("{OPEN} next to {name}"), open),
                _ => (name.into(), place),
            };
            let made = Step { name: name_told, target: in_picture(target), list, shapes };
            click_on(&mut scene, name);
            made
        };
        (0..SMALL.len()).map(step).collect()
    }

    fn click(self, scene: &Scene, step: usize) -> &'static str {
        match self {
            Self::Small => SMALL[step],
            Self::Large => LARGE[step],
            // Now and then something that stays where it is.
            Self::Scrolled | Self::Rows if step % 4 == 3 => ["Bold", "Italic", "Export"][step / 4],
            Self::Scrolled | Self::Rows => {
                let is_link = |part: &&Part| part.role == "link" && part.is_shown && part.name != OPEN;
                let links: Vec<&Part> = scene.parts.iter().filter(is_link).collect();
                links[(step * 37 + 5) % links.len()].name
            }
        }
    }

    fn scene(self) -> Scene {
        let mut scene = Scene::export();
        if self != Self::Small {
            // The scrolled page goes on with the same towns under other names.
            let pages = if matches!(self, Self::Scrolled | Self::Rows) { &["", "New ", "Old ", "Upper "][..] } else { &[""] };
            let towns = pages.iter().flat_map(|page| CITIES.iter().map(move |city| format!("{page}{city}")));
            let links = towns.enumerate().flat_map(|(row, town)| {
                TOPICS.iter().enumerate().map(move |(column, topic)| {
                    // In rows, every other column is the link next to the one before it.
                    let is_open = self == Self::Rows && column % 2 == 1;
                    let name = if is_open { OPEN } else { format!("{topic} in {town}").leak() };
                    part("link", name, 460.0 + column as f64 * 134.0, 180.0 + row as f64 * 40.0, 130.0, 36.0)
                })
            });
            scene.parts.extend(links);
            scene.parts.iter_mut().for_each(show_in_view);
        }
        scene
    }

    /// Moves what moves before this step.
    fn prepare(self, scene: &mut Scene, step: usize) {
        let moves = |part: &Part| match self {
            Self::Small => step == CHAPTERS_MOVE_AT && part.name.starts_with("Chapter "),
            Self::Large => {
                part.role == "link" && (step == PAGE_MOVES_AT || step == COLUMN_MOVES_AT && part.name.starts_with(TOPICS[0]))
            }
            Self::Scrolled | Self::Rows => part.role == "link",
        };
        let by = if matches!(self, Self::Scrolled | Self::Rows) { SCROLLS[step] } else { MOVED_BY };
        scene.parts.iter_mut().filter(|part| moves(part)).for_each(|part| part.place.y += by);
        scene.parts.iter_mut().for_each(show_in_view);
    }
}

fn show_in_view(part: &mut Part) {
    if part.role == "link" {
        part.is_shown = VIEW.contains(&part.place.center().y);
    }
}

/// The steps in a real window. Each clicks something whose name is there only once.
fn recorded(folder: &Path) -> Result<Vec<Step>, Failure> {
    let mut files = std::fs::read_dir(folder)?.map(|file| Ok(file?.path())).collect::<Result<Vec<_>, std::io::Error>>()?;
    files.sort();
    let step = |(step, file): (usize, &PathBuf)| {
        let list = std::fs::read_to_string(file)?;
        let controls: Vec<(&str, &str, Rect2D)> = list.lines().filter_map(control).collect();
        let is_only = |name: &str| controls.iter().filter(|(_, other, _)| *other == name).count() == 1;
        let is_target = |(role, name, place): &&(&str, &str, Rect2D)| {
            const WHOLE: [&str; 5] = ["frame", "window", "document web", "dialog", "scroll pane"];
            !WHOLE.iter().any(|whole| role.starts_with(whole)) && is_only(name) && place.y >= 0.0 && place.max_y() <= 576.0
        };
        let targets: Vec<_> = controls.iter().filter(is_target).collect();
        let (_, name, target) = targets.get((step * 37 + 5) % targets.len().max(1)).ok_or("Nothing to click")?;
        let shapes = controls.iter().map(|(_, _, place)| (*place, 160)).collect();
        Ok(Step { name: (*name).into(), target: *target, shapes, list: list.clone() })
    };
    files.iter().enumerate().map(step).collect()
}

/// The role, name and place in a line of a list.
fn control(line: &str) -> Option<(&str, &str, Rect2D)> {
    let (line, place) = line.trim().strip_suffix(')')?.rsplit_once(" @(")?;
    let numbers: Vec<f64> = place.split([',', ' ', 'x']).filter_map(|number| number.parse().ok()).collect();
    let [x, y, width, height] = numbers[..] else { return None };
    let (role, rest) = line.split_once("] ")?.1.split_once(" \"")?;
    Some((role, rest.split_once('"')?.0, Rect2D::new(x - width / 2.0, y - height / 2.0, width, height)))
}

/// Claude Code, and the text of its last answer.
struct Heard(Claude, Arc<Mutex<String>>);

#[async_trait::async_trait]
impl Agent for Heard {
    type Session = <Claude as Agent>::Session;

    fn capabilities(&self) -> ProviderCapabilities {
        self.0.capabilities()
    }

    async fn health(&self) -> ProviderHealth {
        self.0.health().await
    }

    async fn start(&self) -> Result<Self::Session, ProviderError> {
        self.0.start().await
    }

    async fn renew(&self, session: Self::Session) -> Result<Self::Session, ProviderError> {
        self.0.renew(session).await
    }

    fn is_usable(&self, session: &mut Self::Session) -> bool {
        self.0.is_usable(session)
    }

    async fn ask(
        &self,
        session: &mut Self::Session,
        question: &Question,
        on_text: TextHandler<'_>,
    ) -> Result<decision::Answer, ProviderError> {
        let answer = self.0.ask(session, question, on_text).await?;
        *self.1.lock().unwrap_or_else(PoisonError::into_inner) = answer.text.clone();
        Ok(answer)
    }

    async fn interrupt(&self, session: &mut Self::Session) -> bool {
        self.0.interrupt(session).await
    }
}

struct Score {
    window: String,
    way: Way,
    step: usize,
    is_right: bool,
    first_token: f64,
    first_action: Option<f64>,
    /// Tokens that this question added to the conversation.
    new: u64,
    /// Tokens that were in the conversation before it.
    cached: u64,
}

pub async fn run(options: Options) -> Result<(), Failure> {
    trace::collect();
    println!("load before {}", crate::load()?);
    let mut windows = Vec::new();
    for folder in &options.lists {
        windows.push((folder.file_name().unwrap_or_default().to_string_lossy().into_owned(), recorded(folder)?));
    }
    if windows.is_empty() {
        windows.extend(options.windows.iter().map(|size| (format!("{size:?}"), size.steps())));
    }
    let kinds: Vec<_> = windows.iter().flat_map(|window| options.ways.iter().map(move |way| (window, *way))).collect();
    let mut scores = Vec::new();
    for round in 0..options.rounds {
        // In turns, and in another order each time, since the service is faster at some times.
        for place in 0..kinds.len() {
            let ((window, steps), way) = kinds[(place + round) % kinds.len()];
            scores.extend(conversation(window, steps, way, &options).await?);
        }
    }
    println!("\nWithout the first question of each conversation, medians (p90), milliseconds from the request:");
    for ((window, _), way) in kinds {
        let own: Vec<&Score> = scores.iter().filter(|score| (&score.window, score.way) == (window, way)).collect();
        let later = |value: fn(&Score) -> Option<f64>| {
            let values: Vec<f64> = own.iter().filter(|score| score.step > 0).filter_map(|score| value(score)).collect();
            format!("{:.0} ({:.0})", percentile(&values, 0.5), percentile(&values, 0.9))
        };
        println!(
            "{window} {way:?}: first token {}, first action {}, new tokens {}, cached tokens {}, {} of {} clicks right",
            later(|score| Some(score.first_token)),
            later(|score| score.first_action),
            later(|score| Some(score.new as f64)),
            later(|score| Some(score.cached as f64)),
            own.iter().filter(|score| score.is_right).count(),
            own.len(),
        );
    }
    println!("load after {}", crate::load()?);
    Ok(())
}

/// Prints how much shorter the message of a step gets, and the message if it `shows` it, for lists that `outline --show` read in a real window.
pub fn compare(before: &Path, after: &Path, shows: bool) -> Result<(), Failure> {
    let (before, after) = (std::fs::read_to_string(before)?, std::fs::read_to_string(after)?);
    let step = |ax_summary: String| TurnContext::new("", ScreenFrame { ax_summary, ..ScreenFrame::default() });
    let (known, now) = (Known::from(before), step(after));
    let length = |tells: Controls, context: &TurnContext| prompt::for_next_step(context, tells, &known).text.chars().count();
    let rest = length(Controls::Whole, &step(String::new()));
    let ways = [Controls::Whole, Controls::Changes, Controls::Moves, Controls::Ids];
    let [whole, changes, moves, ids] = ways.map(|tells| length(tells, &now) - rest);
    println!("{whole} characters whole, {changes} as changes, {moves} with moves, {ids} with ids");
    if shows {
        println!("{}", prompt::for_next_step(&now, Controls::Ids, &known).text);
    }
    Ok(())
}

async fn conversation(window: &str, steps: &[Step], way: Way, options: &Options) -> Result<Vec<Score>, Failure> {
    let claude = Claude::new(Program("claude".into()), options.model.as_deref());
    let said = Arc::new(Mutex::new(String::new()));
    let provider = CliProvider::telling(Heard(claude, said.clone()), way.into());
    provider.warm_up().await;
    let mut scores = Vec::new();
    for (index, step) in steps.iter().enumerate() {
        let context = context(steps, index, options.no_picture);
        trace::take();
        let answer = provider.decide(&context, &|_| {}, &CancellationToken::new()).await?;
        let marks = trace::take();
        let at = |stage: Stage| marks.iter().find(|mark| mark.stage == stage).map(|mark| mark.at_ms);
        let sent = at(Stage::RequestSent).unwrap_or(f64::NAN);
        let click = answer.actions.first().filter(|action| action.kind == Kind::Click);
        let point = click.and_then(|click| Some(Point2D::new(click.x?, click.y?)));
        let usage = answer.usage.unwrap_or_default();
        let score = Score {
            window: window.into(),
            way,
            step: index,
            is_right: point.is_some_and(|point| step.target.contains(point)),
            first_token: at(Stage::FirstToken).unwrap_or(f64::NAN) - sent,
            first_action: at(Stage::FirstActionParsed).map(|at| at - sent),
            new: usage.input_tokens + usage.written_input_tokens,
            cached: usage.cached_input_tokens,
        };
        let said = said.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let by_id = if said.contains("\"#") { ", by id" } else { "" };
        println!(
            "{} {window} {way:?} {:>2} {:<15} first token {:>5.0}, first action {:>5.0}, new {:>5}, cached {:>6}, written {:>4}, list {:>5} characters{by_id}",
            if score.is_right { "right" } else { "WRONG" },
            index + 1,
            step.name,
            score.first_token,
            score.first_action.unwrap_or(f64::NAN),
            score.new,
            score.cached,
            usage.output_tokens,
            step.list.chars().count(),
        );
        if !score.is_right {
            println!("      Aimed at {point:?} for {:?}, answered {said}", step.target);
        }
        scores.push(score);
    }
    provider.shutdown().await;
    Ok(scores)
}

/// What the window does when a part is clicked. A click in a dialog or menu closes it.
fn click_on(scene: &mut Scene, name: &str) {
    if let Some(open) = scene.part(name).within {
        let is_in = |part: &&mut Part| part.name == open || part.within == Some(open);
        scene.parts.iter_mut().filter(is_in).for_each(|part| part.is_shown = false);
    }
    scene.parts.iter_mut().filter(|part| part.name == name).for_each(Part::toggle);
    let shows: Vec<&str> = scene
        .effects
        .iter()
        .filter(|effect| effect.on == Cause::Click(scene.part(name).name))
        .flat_map(|effect| effect.shows)
        .copied()
        .collect();
    scene.parts.iter_mut().filter(|part| shows.contains(&part.name)).for_each(|part| part.is_shown = true);
}

fn display() -> DisplayDescriptor {
    DisplayDescriptor { id: 0, bounds: Rect2D::new(0.0, 0.0, 1920.0, 1080.0), scale_factor: 1.0 }
}

/// Every picture is as large as Skyplane makes one of this display.
fn mapping(display: &DisplayDescriptor) -> ImageMapping<'_> {
    ImageMapping { image_width: 1024, image_height: 576, display }
}

fn context(steps: &[Step], index: usize, no_picture: bool) -> TurnContext {
    let step = &steps[index];
    let mut canvas = Canvas::screen(1920, 1080);
    for (Rect2D { x, y, width, height }, brightness) in &step.shapes {
        canvas.fill([x / 1024.0, y / 576.0, width / 1024.0, height / 576.0], *brightness);
    }
    let picture = Picture::new(canvas.raw(), monotonic_ms()).expect("a full picture");
    let clicked = |name: &str| ActionOutcome {
        action_id: new_id(),
        kind: Kind::Click,
        reason: format!("Click {name}"),
        succeeded: true,
        detail: "Clicked".into(),
        duration_ms: 200.0,
        skipped_due_to_stale_frame: false,
        cancelled: false,
        safe_to_replan: false,
        advice: None,
    };
    let instruction = format!("Click {}", step.name);
    let frame = ScreenFrame {
        sequence: index as u64 + 1,
        monotonic_ms: monotonic_ms(),
        image_width: picture.width,
        image_height: picture.height,
        display: display(),
        jpeg: picture.jpeg().into(),
        frontmost_app: "KWrite".into(),
        frontmost_app_id: "org.kde.kwrite".into(),
        window_title: "Draft".into(),
        ax_summary: step.list.clone(),
        is_described: no_picture,
        ..ScreenFrame::default()
    };
    TurnContext {
        task_id: 1,
        task_title: "Work on the draft".into(),
        previous_outcomes: steps[..index].last().iter().map(|step| clicked(&step.name)).collect(),
        step_index: index,
        max_steps: 14,
        display_changed_since_last_step: index > 0,
        ms_since_last_action: (index > 0).then_some(900.0),
        leaves_out_picture: no_picture,
        ..TurnContext::new(instruction, frame)
    }
}
