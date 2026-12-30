//! The `skyplane-desktop` command.

mod ask;
mod desktop;
mod dry_run;
mod folders;
mod key;
#[cfg(target_os = "linux")]
mod press;
#[cfg(target_os = "linux")]
mod program;
mod providers;
mod settings;
mod setup;
mod updates;
mod voice;

use cg_core::system;
use cg_providers::api::Http;
use cg_providers::keys::Keyring;
use cg_providers::registry::Registry;
use clap::{Parser, Subcommand};
use settings::{Settings, SettingsFile};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;
use tokio::runtime::Runtime;

type Failure = Box<dyn std::error::Error + Send + Sync>;

#[derive(Parser)]
#[command(
    name = "skyplane-desktop",
    version,
    about = format!("Desktop assistant for {}", system::NAME),
    long_about = format!("Desktop assistant for {}. Without a command it shows its bar.", system::NAME)
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Ask one question and print the answer. No screenshot is taken.
    Ask(ask::Args),
    #[cfg(target_os = "linux")]
    /// Press a shortcut of the running Skyplane, for a key that the desktop's own settings bind.
    Press(press::Press),
    #[cfg(target_os = "linux")]
    /// Let go of a shortcut that `press` holds.
    Release(press::Key),
    /// Compare what your routines would have done without the model with what the model did.
    DryRun,
    /// List the model providers and whether they are ready.
    Providers,
    #[command(subcommand, about = format!("Store or remove an API key in the system {}", system::KEYRING))]
    Key(key::Command),
    /// Voice models and speech recognition.
    #[command(subcommand)]
    Voice(voice::Command),
}

/// What still runs then is of no use to anyone.
const EXIT_LIMIT: Duration = Duration::from_secs(1);

fn main() -> ExitCode {
    let command = Cli::parse().command;
    let ended = Runtime::new().map_err(Failure::from).and_then(|runtime| {
        let ended = match command {
            // The interface needs the main thread.
            None => desktop::run(&runtime),
            Some(command) => runtime.block_on(run(command)),
        };
        runtime.shutdown_timeout(EXIT_LIMIT);
        ended
    });
    match ended {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

async fn run(command: Command) -> Result<(), Failure> {
    let registry = || registry(&SettingsFile::open(folders::settings()).get());
    match command {
        Command::Ask(args) => ask::run(&registry()?, args).await,
        #[cfg(target_os = "linux")]
        Command::Press(args) => press::press(args).await,
        #[cfg(target_os = "linux")]
        Command::Release(key) => press::release(key).await,
        Command::DryRun => dry_run::run(),
        Command::Providers => providers::run(&registry()?).await,
        Command::Key(command) => key::run(&registry()?, command).await,
        Command::Voice(command) => voice::run(command).await,
    }
}

fn registry(settings: &Settings) -> Result<Registry, Failure> {
    let from_environment = std::env::var("SKYPLANE_DESKTOP_ACP_COMMAND").ok();
    let name = std::env::var("SKYPLANE_DESKTOP_ACP_NAME").unwrap_or_default();
    let command = from_environment.or_else(|| settings.custom_agent.clone()).unwrap_or_default();
    let environment = Box::new(|name: &str| std::env::var(name).ok());
    Ok(Registry::new(Arc::new(Keyring), Arc::new(Http::new()?), environment).with_custom_agent(&name, &command))
}
