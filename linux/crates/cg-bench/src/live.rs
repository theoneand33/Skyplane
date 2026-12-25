//! The real Claude Code: its start, its first token and the length of its answers.

use crate::Failure;
use async_trait::async_trait;
use cg_bench::desk::outline;
use cg_bench::picture::Canvas;
use cg_bench::scene::Scene;
use cg_bench::script::ONE_CLICK;
use cg_core::capabilities::{ProviderCapabilities, ProviderHealth};
use cg_core::clock::monotonic_ms;
use cg_core::coordinates::ImageMapping;
use cg_core::models::{DisplayDescriptor, Rect2D, ScreenFrame, TurnContext, new_id};
use cg_core::ports::{ModelProvider, ProviderError};
use cg_core::trace;
use cg_desktop::capture::Picture;
use cg_providers::cli::claude::Claude;
use cg_providers::cli::{Agent, CliProvider, Program, Question, TextHandler};
use cg_providers::decision::Answer;
use tokio_util::sync::CancellationToken;

/// Prints what the agent answers.
struct Shown<A>(A, bool);

#[async_trait]
impl<A: Agent> Agent for Shown<A> {
    type Session = A::Session;

    fn capabilities(&self) -> ProviderCapabilities {
        self.0.capabilities()
    }

    async fn health(&self) -> ProviderHealth {
        self.0.health().await
    }

    async fn start(&self) -> Result<A::Session, ProviderError> {
        self.0.start().await
    }

    async fn renew(&self, session: A::Session) -> Result<A::Session, ProviderError> {
        self.0.renew(session).await
    }

    fn is_usable(&self, session: &mut A::Session) -> bool {
        self.0.is_usable(session)
    }

    async fn ask(
        &self,
        session: &mut A::Session,
        question: &Question,
        on_text: TextHandler<'_>,
    ) -> Result<Answer, ProviderError> {
        let answer = self.0.ask(session, question, on_text).await?;
        if self.1 {
            println!("{}\n", answer.text);
        }
        Ok(answer)
    }

    async fn interrupt(&self, session: &mut A::Session) -> bool {
        self.0.interrupt(session).await
    }
}

pub async fn run(questions: usize, model: Option<&str>, show: bool) -> Result<(), Failure> {
    trace::collect();
    let provider = CliProvider::new(Shown(Claude::new(Program("claude".into()), model), show));
    let canvas = Canvas::screen(1920, 1080);
    let picture = Picture::new(canvas.raw(), monotonic_ms()).expect("a full picture");
    let jpeg = picture.jpeg();
    for number in 1..=questions {
        trace::take();
        let start = monotonic_ms();
        let context = context(&picture, jpeg.clone());
        let decision = provider.decide(&context, &|_| {}, &CancellationToken::new()).await?;
        let marks = trace::take();
        println!("question {number}, {}, {:?}", if number == 1 { "new process" } else { "same process" }, decision.usage);
        for mark in marks {
            println!("  {:<22}{:>8.0} ms", mark.stage.name(), mark.at_ms - start);
        }
    }
    provider.shutdown().await;
    Ok(())
}

/// The first step of "click Save", with a made-up screen.
fn context(picture: &Picture, jpeg: Vec<u8>) -> TurnContext {
    let bounds = Rect2D::new(0.0, 0.0, 1920.0, 1080.0);
    let display = DisplayDescriptor { id: 0, bounds, scale_factor: 1.0, is_primary: true };
    let mapping = ImageMapping { image_width: picture.width, image_height: picture.height, display: &display };
    let ax_summary = format!("[Open Apps] KWrite\n{}", outline(&Scene::editor(), mapping));
    TurnContext {
        turn_id: new_id(),
        task_id: 1,
        task_title: ONE_CLICK.into(),
        user_instruction: ONE_CLICK.into(),
        frame: ScreenFrame {
            sequence: 1,
            monotonic_ms: monotonic_ms(),
            display,
            image_width: picture.width,
            image_height: picture.height,
            jpeg: jpeg.into(),
            perceptual_hash: 0,
            frontmost_app: "KWrite".into(),
            frontmost_app_id: "org.kde.kwrite".into(),
            window_title: "Draft".into(),
            ax_summary,
            is_described: false,
            controls: None,
            ground: None,
            shades: None,
        },
        recent_history: Vec::new(),
        memory_context: String::new(),
        previous_outcomes: Vec::new(),
        step_index: 0,
        max_steps: 14,
        display_changed_since_last_step: false,
        ms_since_last_action: None,
        leaves_out_picture: false,
        live: None,
    }
}
