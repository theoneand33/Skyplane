//! The `skyplane-desktop-bench` command. See `linux/docs/performance.md`.

mod cases;
mod live;
#[cfg(target_os = "linux")]
mod skydive;
mod stages;
mod tree;

use cg_bench::report::{Measured, percentile, table};
use cg_bench::run::{SCENARIOS, Scenario};
use cg_core::engine::EngineConfig;
use clap::{Parser, Subcommand};
use std::collections::HashMap;
use std::process::{ExitCode, Stdio};
use std::sync::Arc;
use tokio::process::Command;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

type Failure = Box<dyn std::error::Error + Send + Sync>;

#[derive(Parser)]
#[command(about = "Measures where the time between a request and its first action goes")]
struct Cli {
    #[command(subcommand)]
    command: Task,
}

/// Experiments of the engine, each off without its option.
#[derive(clap::Args, Clone, Copy)]
struct Tries {
    /// With `EngineConfig::sets_text`.
    #[arg(long)]
    sets_text: bool,
}

impl Tries {
    fn config(self) -> EngineConfig {
        EngineConfig { sets_text: self.sets_text, ..EngineConfig::default() }
    }

    /// The same for another process.
    fn options(self) -> impl Iterator<Item = &'static str> {
        self.sets_text.then_some("--sets-text").into_iter()
    }
}

#[derive(Subcommand)]
enum Task {
    /// Whole requests against a scripted model and desktop with fixed delays.
    Loop {
        /// How often each scenario runs.
        #[arg(long, default_value_t = 20)]
        runs: usize,
        /// Only these scenarios, with commas between them.
        #[arg(long, value_delimiter = ',')]
        scenario: Vec<String>,
        /// How many runs may be under way at once. More than one is for a quick look only: they
        /// compete for the processor, which makes Skyplane's own part longer.
        #[arg(long, default_value_t = 1)]
        at_once: usize,
        #[command(flatten)]
        tries: Tries,
    },
    /// One run of a scenario, as data. `loop` starts these.
    #[command(hide = true)]
    Run {
        scenario: String,
        #[command(flatten)]
        tries: Tries,
    },
    /// Replaces the text of the fields in the window of `windows/replace.sh`, in one way after the other.
    #[cfg(target_os = "linux")]
    Replace {
        #[arg(long, default_value_t = 10)]
        runs: usize,
        /// Only these fields, with commas between them.
        #[arg(long, value_delimiter = ',')]
        field: Vec<String>,
        /// In which ways, with commas between them: pause or set.
        #[arg(long, value_delimiter = ',', default_value = "pause,set")]
        way: Vec<stages::Way>,
    },
    /// Stages that do not need a desktop: pictures and speech recognition.
    Stages {
        #[arg(long, default_value_t = 20)]
        runs: usize,
    },
    #[cfg(target_os = "linux")]
    /// Reads the controls of an open window. Needs a session with accessibility.
    Outline {
        #[arg(long)]
        pid: u32,
        #[arg(long)]
        title: String,
        #[arg(long, default_value_t = 20)]
        runs: usize,
        #[arg(long)]
        show: bool,
        /// Tells places in pixels of a picture for the model, which is 1024 wide.
        #[arg(long)]
        small: bool,
    },
    /// Gives made-up requests to the Claude Code you are signed in to, and scores what its first answer to
    /// each does to a made-up desktop. Every case counts as one question against your subscription.
    Cases {
        #[arg(long, default_value_t = 1)]
        runs: usize,
        /// Only cases whose name contains this.
        #[arg(long)]
        only: Option<String>,
        #[arg(long)]
        model: Option<String>,
        /// Only lists them, and asks nobody.
        #[arg(long)]
        list: bool,
    },
    /// Gives whole tasks to the real Skydive on a made-up desktop, and scores how that is in the end. Uses the
    /// Skydive allowance of the ChatGPT account that Codex is signed in to.
    #[cfg(target_os = "linux")]
    Skydive(skydive::Options),
    /// Twelve clicks in one conversation with your Claude Code, with the whole list of controls each time, or
    /// only what changed in it and ids instead of places. Every click counts as one question against your subscription.
    Tree(tree::Options),
    /// How long the whole list of controls is, and what changed in it, for two lists in files.
    Changes {
        before: std::path::PathBuf,
        after: std::path::PathBuf,
        #[arg(long)]
        show: bool,
    },
    /// Asks the Claude Code you are signed in to. Every question counts against your subscription.
    Model {
        #[arg(long, default_value_t = 3)]
        questions: usize,
        #[arg(long)]
        model: Option<String>,
        /// Prints the answers as the model wrote them.
        #[arg(long)]
        show: bool,
    },
}

fn main() -> ExitCode {
    let done = match Cli::parse().command {
        Task::Loop { runs, scenario, at_once, tries } => {
            runtime().and_then(|runtime| runtime.block_on(all(runs, &scenario, at_once.max(1), tries)))
        }
        Task::Run { scenario, tries } => runtime().and_then(|runtime| runtime.block_on(one(&scenario, tries))),
        #[cfg(target_os = "linux")]
        Task::Replace { runs, field, way } => runtime().and_then(|runtime| runtime.block_on(stages::replace(runs, &field, &way))),
        Task::Stages { runs } => runtime().and_then(|runtime| runtime.block_on(stages::run(runs))),
        #[cfg(target_os = "linux")]
        Task::Outline { pid, title, runs, show, small } => {
            runtime().and_then(|runtime| runtime.block_on(stages::outline(pid, title, runs, show, small)))
        }
        Task::Cases { runs, only, model, list } => {
            runtime().and_then(|runtime| runtime.block_on(cases::run(runs, only.as_deref(), model.as_deref(), list)))
        }
        #[cfg(target_os = "linux")]
        Task::Skydive(options) => runtime().and_then(|runtime| runtime.block_on(skydive::run(options))),
        Task::Tree(options) => runtime().and_then(|runtime| runtime.block_on(tree::run(options))),
        Task::Changes { before, after, show } => tree::compare(&before, &after, show),
        Task::Model { questions, model, show } => {
            runtime().and_then(|runtime| runtime.block_on(live::run(questions, model.as_deref(), show)))
        }
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn runtime() -> Result<tokio::runtime::Runtime, Failure> {
    Ok(tokio::runtime::Runtime::new()?)
}

/// How busy the machine is.
fn load() -> std::io::Result<String> {
    let load = if cfg!(windows) {
        let question = "(Get-CimInstance Win32_Processor | Measure-Object LoadPercentage -Average).Average";
        let output = std::process::Command::new("powershell").args(["-NoProfile", "-Command", question]).output()?;
        format!("{} %", String::from_utf8_lossy(&output.stdout).trim())
    } else if cfg!(target_os = "macos") {
        let output = std::process::Command::new("sysctl").args(["-n", "vm.loadavg"]).output()?;
        String::from_utf8_lossy(&output.stdout).into_owned()
    } else {
        std::fs::read_to_string("/proc/loadavg")?
    };
    Ok(load.trim().to_owned())
}

/// Every run in a process of its own: they mostly wait, and a trace belongs to one request.
async fn all(runs: usize, only: &[String], at_once: usize, tries: Tries) -> Result<(), Failure> {
    let wanted = SCENARIOS.iter().filter(|scenario| only.is_empty() || only.iter().any(|name| name == scenario.name));
    let (scenarios, impossible): (Vec<&Scenario>, Vec<&Scenario>) = wanted.partition(|scenario| scenario.is_possible());
    for scenario in impossible {
        println!("Left out {}: SKYPLANE_DESKTOP_MODELS_DIR does not name a folder with the voice model.", scenario.name);
    }
    if scenarios.is_empty() {
        return Err(format!(
            "There is nothing to run for {}.",
            if only.is_empty() { "this machine".into() } else { only.join(", ") }
        )
        .into());
    }
    let how = if at_once == 1 { "one at a time".into() } else { format!("QUICK CHECK, {at_once} at once") };
    println!("{runs} runs each, {how}, load before {}", load()?);
    let program = std::env::current_exe()?;
    let (free, mut started) = (Arc::new(Semaphore::new(at_once)), JoinSet::new());
    for scenario in (0..runs).flat_map(|_| scenarios.clone()) {
        let (program, free) = (program.clone(), free.clone());
        started.spawn(async move {
            let _turn = free.acquire_owned().await?;
            let output = Command::new(program)
                .args(["run", scenario.name])
                .args(tries.options())
                .stderr(Stdio::inherit())
                .output()
                .await?;
            let run: Measured =
                serde_json::from_slice(&output.stdout).map_err(|_| format!("{}: a run broke off", scenario.name))?;
            Ok::<_, Failure>((scenario.name, run))
        });
    }
    let mut by_name: HashMap<&str, Vec<Measured>> = HashMap::new();
    while let Some(run) = started.join_next().await {
        let (name, run) = run??;
        by_name.entry(name).or_default().push(run);
    }
    let mut wrong = 0;
    for scenario in scenarios {
        let runs = by_name.remove(scenario.name).unwrap_or_default();
        let bad = runs.iter().filter(|run| !run.is_right).count();
        wrong += bad;
        println!("\n{}: {}. {bad} of {} did something else than asked.", scenario.name, scenario.about, runs.len());
        let asked: Vec<f64> = runs.iter().map(|run| run.asked as f64).collect();
        println!("  The model was asked {} times (median).", percentile(&asked, 0.5));
        print!("{}", table(&runs));
    }
    println!("\nload after {}", load()?);
    if wrong == 0 { Ok(()) } else { Err(format!("{wrong} wrong runs").into()) }
}

/// One run, for [`all`].
async fn one(name: &str, tries: Tries) -> Result<(), Failure> {
    let scenario = Scenario::find(name).ok_or_else(|| format!("There is no scenario called {name}."))?;
    let run = scenario.run(std::env::current_exe()?.with_file_name("scripted-claude"), tries.config()).await;
    println!("{}", serde_json::to_string(&Measured::from(&run))?);
    Ok(())
}
