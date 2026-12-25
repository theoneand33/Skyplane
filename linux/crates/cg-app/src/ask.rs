//! `skyplane-desktop ask`: one question, one printed answer, nothing done on the desktop.

use crate::Failure;
use cg_core::clock::monotonic_ms;
use cg_core::models::{DisplayDescriptor, Rect2D, ScreenFrame, TurnContext, new_id};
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
    TurnContext {
        turn_id: new_id(),
        task_id: 0,
        task_title: "Question from the command line".into(),
        user_instruction: question,
        frame: no_screen(),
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

fn no_screen() -> ScreenFrame {
    ScreenFrame {
        sequence: 0,
        monotonic_ms: monotonic_ms(),
        display: DisplayDescriptor { id: 0, bounds: Rect2D::new(0.0, 0.0, 0.0, 0.0), scale_factor: 1.0, is_primary: true },
        image_width: 0,
        image_height: 0,
        jpeg: Vec::new().into(),
        perceptual_hash: 0,
        frontmost_app: String::new(),
        frontmost_app_id: String::new(),
        window_title: String::new(),
        ax_summary: String::new(),
        is_described: false,
        controls: None,
        ground: None,
        shades: None,
    }
}
