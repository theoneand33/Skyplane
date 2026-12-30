//! What it brings to tell the real Claude Code only which controls changed. One conversation is twelve clicks in one
//! made-up window, which opens and closes a dialog and menus and moves some of its parts. Both ways get the same
//! steps, whatever the model answers, and each click is judged. The picture has no labels, so only the list of
//! controls tells where something is.

use crate::Failure;
use cg_bench::desk::outline;
use cg_bench::picture::Canvas;
use cg_bench::report::percentile;
use cg_bench::scene::{Cause, Part, Scene, part};
use cg_bench::script::SCALE;
use cg_core::clock::monotonic_ms;
use cg_core::coordinates::ImageMapping;
use cg_core::models::{ActionOutcome, DesktopActionKind as Kind, DisplayDescriptor, Point2D, Rect2D};
use cg_core::models::{ScreenFrame, TurnContext, new_id};
use cg_core::ports::ModelProvider;
use cg_core::trace::{self, Stage};
use cg_desktop::capture::Picture;
use cg_providers::cli::claude::Claude;
use cg_providers::cli::{CliProvider, Program};
use cg_providers::prompt;
use clap::{Args, ValueEnum};
use std::path::Path;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Size {
    /// 24 to 31 controls.
    Small,
    /// The same with a page of 190 links.
    Large,
}

#[derive(Args)]
pub struct Options {
    /// Conversations of each kind.
    #[arg(long, default_value_t = 3)]
    rounds: usize,
    #[arg(long, value_enum, value_delimiter = ',', default_value = "small,large")]
    windows: Vec<Size>,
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

impl Size {
    fn clicks(self) -> &'static [&'static str; 12] {
        match self {
            Self::Small => &SMALL,
            Self::Large => &LARGE,
        }
    }

    fn scene(self) -> Scene {
        let mut scene = Scene::export();
        if self == Self::Large {
            let links = CITIES.iter().enumerate().flat_map(|(row, city)| {
                TOPICS.iter().enumerate().map(move |(column, topic)| {
                    let name = format!("{topic} in {city}").leak();
                    part("link", name, 460.0 + column as f64 * 134.0, 180.0 + row as f64 * 40.0, 130.0, 36.0)
                })
            });
            scene.parts.extend(links);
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
        };
        scene.parts.iter_mut().filter(|part| moves(part)).for_each(|part| part.place.y += MOVED_BY);
    }
}

struct Score {
    size: Size,
    tells_changes: bool,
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
    let kinds: Vec<(Size, bool)> = options.windows.iter().flat_map(|size| [(*size, false), (*size, true)]).collect();
    let mut scores = Vec::new();
    for round in 0..options.rounds {
        // In turns, and in another order each time, since the service is faster at some times.
        for place in 0..kinds.len() {
            let (size, tells_changes) = kinds[(place + round) % kinds.len()];
            scores.extend(conversation(size, tells_changes, &options).await?);
        }
    }
    println!("\nWithout the first question of each conversation, medians (p90), milliseconds from the request:");
    for (size, tells_changes) in kinds {
        let own: Vec<&Score> = scores.iter().filter(|score| (score.size, score.tells_changes) == (size, tells_changes)).collect();
        let later = |value: fn(&Score) -> Option<f64>| {
            let values: Vec<f64> = own.iter().filter(|score| score.step > 0).filter_map(|score| value(score)).collect();
            format!("{:.0} ({:.0})", percentile(&values, 0.5), percentile(&values, 0.9))
        };
        println!(
            "{size:?} {}: first token {}, first action {}, new tokens {}, cached tokens {}, {} of {} clicks right",
            way(tells_changes),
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

/// Prints how much shorter the message of a step gets, for lists that `outline --show` read in a real window.
pub fn compare(before: &Path, after: &Path) -> Result<(), Failure> {
    let (before, after) = (std::fs::read_to_string(before)?, std::fs::read_to_string(after)?);
    let step = |ax_summary: String| TurnContext::new("", ScreenFrame { ax_summary, ..ScreenFrame::default() });
    let (known, now) = (prompt::controls(&step(before)), step(after));
    let length = |text: String| text.chars().count();
    let rest = length(prompt::for_step(&step(String::new())));
    let whole = length(prompt::for_step(&now)) - rest;
    let told = length(prompt::for_next_step(&now, Some(&known))) - rest;
    println!("{whole} characters whole, {told} told");
    Ok(())
}

fn way(tells_changes: bool) -> &'static str {
    if tells_changes { "changes" } else { "whole" }
}

async fn conversation(size: Size, tells_changes: bool, options: &Options) -> Result<Vec<Score>, Failure> {
    let claude = Claude::new(Program("claude".into()), options.model.as_deref());
    let provider = CliProvider::telling_changes(claude, tells_changes);
    provider.warm_up().await;
    let mut scene = size.scene();
    let mut scores = Vec::new();
    for (step, name) in size.clicks().iter().enumerate() {
        size.prepare(&mut scene, step);
        let context = context(&scene, size.clicks(), step, options.no_picture);
        trace::take();
        let answer = provider.decide(&context, &|_| {}, &CancellationToken::new()).await?;
        let marks = trace::take();
        let at = |stage: Stage| marks.iter().find(|mark| mark.stage == stage).map(|mark| mark.at_ms);
        let sent = at(Stage::RequestSent).unwrap_or(f64::NAN);
        let click = answer.actions.first().filter(|action| action.kind == Kind::Click);
        let point = click.and_then(|click| Some(Point2D::new(click.x? / SCALE, click.y? / SCALE)));
        let usage = answer.usage.unwrap_or_default();
        let score = Score {
            size,
            tells_changes,
            step,
            is_right: point.is_some_and(|point| scene.part(name).place.contains(point)),
            first_token: at(Stage::FirstToken).unwrap_or(f64::NAN) - sent,
            first_action: at(Stage::FirstActionParsed).map(|at| at - sent),
            new: usage.input_tokens + usage.written_input_tokens,
            cached: usage.cached_input_tokens,
        };
        println!(
            "{} {size:?} {} {:>2} {name:<15} first token {:>5.0}, first action {:>5.0}, new {:>5}, cached {:>6}, written {:>4}, list {:>5} characters",
            if score.is_right { "right" } else { "WRONG" },
            way(tells_changes),
            step + 1,
            score.first_token,
            score.first_action.unwrap_or(f64::NAN),
            score.new,
            score.cached,
            usage.output_tokens,
            context.frame.ax_summary.chars().count(),
        );
        if !score.is_right {
            println!("      Aimed at {point:?}, did {:?}, said {:?}", answer.actions, answer.spoken_reply);
        }
        scores.push(score);
        click_on(&mut scene, name);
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

fn context(scene: &Scene, clicks: &[&str], step: usize, no_picture: bool) -> TurnContext {
    let bounds = Rect2D::new(0.0, 0.0, 1920.0, 1080.0);
    let mut canvas = Canvas::screen(1920, 1080);
    for part in scene.parts.iter().filter(|part| part.is_shown) {
        let Rect2D { x, y, width, height } = part.place;
        canvas.fill([x / 1920.0, y / 1080.0, width / 1920.0, height / 1080.0], if part.role == "dialog" { 245 } else { 160 });
    }
    let picture = Picture::new(canvas.raw(), monotonic_ms()).expect("a full picture");
    let display = DisplayDescriptor { id: 0, bounds, scale_factor: 1.0 };
    let mapping = ImageMapping { image_width: picture.width, image_height: picture.height, display: &display };
    let ax_summary = format!("[Open Apps] KWrite\n{}", outline(scene, mapping));
    let clicked = |name: &&str| ActionOutcome {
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
    let instruction = format!("Click {}", clicks[step]);
    let frame = ScreenFrame {
        sequence: step as u64 + 1,
        monotonic_ms: monotonic_ms(),
        image_width: picture.width,
        image_height: picture.height,
        display,
        jpeg: picture.jpeg().into(),
        frontmost_app: "KWrite".into(),
        frontmost_app_id: "org.kde.kwrite".into(),
        window_title: "Draft".into(),
        ax_summary,
        is_described: no_picture,
        ..ScreenFrame::default()
    };
    TurnContext {
        task_id: 1,
        task_title: "Work on the draft".into(),
        previous_outcomes: clicks[..step].last().iter().copied().map(clicked).collect(),
        step_index: step,
        max_steps: 14,
        display_changed_since_last_step: step > 0,
        ms_since_last_action: (step > 0).then_some(900.0),
        leaves_out_picture: no_picture,
        ..TurnContext::new(instruction, frame)
    }
}
