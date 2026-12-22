//! The `cloudglide` command.

mod ask;
mod folders;
mod key;
mod providers;
mod voice;

use cg_providers::api::Http;
use cg_providers::keys::Keyring;
use cg_providers::registry::Registry;
use clap::{Parser, Subcommand};
use std::process::ExitCode;
use std::sync::Arc;

type Failure = Box<dyn std::error::Error + Send + Sync>;

#[derive(Parser)]
#[command(version, about = "Desktop assistant for KDE Plasma")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Ask one question and print the answer. No screenshot is taken.
    Ask(ask::Args),
    /// List the model providers and whether they are ready.
    Providers,
    /// Store or remove an API key in the system keyring.
    #[command(subcommand)]
    Key(key::Command),
    /// Voice models and speech recognition.
    #[command(subcommand)]
    Voice(voice::Command),
}

#[tokio::main]
async fn main() -> ExitCode {
    match run(Cli::parse().command).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

async fn run(command: Command) -> Result<(), Failure> {
    let registry = Registry {
        keys: Arc::new(Keyring),
        transport: Arc::new(Http::new()?),
        environment: Box::new(|name| std::env::var(name).ok()),
        custom_agent: std::sync::Mutex::new(
            std::env::var("CLOUDGLIDE_ACP_COMMAND")
                .ok()
                .map(|command| (std::env::var("CLOUDGLIDE_ACP_NAME").unwrap_or_default(), command)),
        ),
    };
    match command {
        Command::Ask(args) => ask::run(&registry, args).await,
        Command::Providers => providers::run(&registry).await,
        Command::Key(command) => key::run(&registry, command).await,
        Command::Voice(command) => voice::run(command).await,
    }
}
