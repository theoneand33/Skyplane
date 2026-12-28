//! `skyplane-desktop ask`: one question, one printed answer, nothing done on the desktop.

use crate::Failure;
use cg_core::clock::monotonic_ms;
use cg_core::models::{ScreenFrame, TurnContext};
use cg_providers::registry::Registry;
use tokio_util::sync::CancellationToken;

#[derive(clap::Args)]
pub struct Args {
    /// Provider id, as listed by `skyplane-desktop providers`.
    #[arg(long)]
    provider: Option<String>,
    #[arg(long, requires = "provider")]
    model: Option<String>,
    question: String,
}

pub async fn run(registry: &Registry, args: Args) -> Result<(), Failure> {
    let provider = match &args.provider {
        Some(id) => {
            registry.provider(id, args.model.as_deref()).await.ok_or_else(|| format!("There is no provider called {id}."))?
        }
        None => {
            registry.choose(None, None).await.provider.ok_or("No model provider is ready. See skyplane-desktop providers.")?
        }
    };
    let cancel = CancellationToken::new();
    let context = context(args.question);
    let decision = tokio::select! {
        decision = provider.decide(&context, &|_| {}, &cancel) => decision,
        _ = tokio::signal::ctrl_c() => return Err("Cancelled".into()),
    };
    provider.shutdown().await;
    let decision = decision?;
    if decision.spoken_reply.trim().is_empty() {
        return Err("The model proposed desktop actions instead of an answer. This command only answers questions.".into());
    }
    println!("{}", decision.spoken_reply.trim());
    Ok(())
}

fn context(question: String) -> TurnContext {
    let no_screen = ScreenFrame { monotonic_ms: monotonic_ms(), ..ScreenFrame::default() };
    TurnContext { task_title: "Question from the command line".into(), ..TurnContext::new(question, no_screen) }
}
