//! The real bar and assistant over the made-up desktop and the scripted model, for a Wayland session
//! without Plasma such as a headless `sway`:
//!
//! `SKYPLANE_DESKTOP_TRACE=1 cargo run -p cg-bench --example bar -- "click Save, then click Bold"`
//!
//! Each argument is a typed request. After "stop:" it is stopped while it runs. Every state the bar
//! shows is printed. It quits at the end, or stays with `--stay`.

#[path = "../../cg-ui/tests/ui/fixtures.rs"]
#[allow(dead_code)]
mod fixtures;

use cg_bench::desk::Desk;
use cg_bench::scene::Scene;
use cg_bench::voice::Recorded;
use cg_core::assistant::{Assistant, Order, Setup, SharingState};
use cg_core::engine::{EngineConfig, TurnEngine};
use cg_core::memory::MemoryStore;
use cg_core::models::AssistantState;
use cg_core::ports::ModelProvider;
use cg_core::safety::SafetyPolicy;
use cg_desktop::session::SharedDesktop;
use cg_providers::cli::claude::Claude;
use cg_providers::cli::{CliProvider, Program};
use cg_ui::setup::SetupOrder;
use cg_ui::shell::{self, Links};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, watch};
use tokio::time::sleep;

const APP_ID: &str = "io.github.theoneand33.Skyplane.Bench";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut requests: Vec<String> = std::env::args().skip(1).collect();
    let stays = requests.iter().any(|request| request == "--stay");
    requests.retain(|request| request != "--stay");
    let runtime = tokio::runtime::Runtime::new()?;
    let _guard = runtime.enter();
    shell::check()?;
    let model = std::env::current_exe()?.with_file_name("../scripted-claude").with_extension(std::env::consts::EXE_EXTENSION);
    let provider = Arc::new(CliProvider::new(Claude::new(Program(model), None)));
    runtime.block_on(provider.warm_up());
    let desk = Desk::new(Scene::editor());
    let (reduced_motion, reduced) = watch::channel(true);
    let desktop = Arc::new(SharedDesktop::new(desk.clone()).with_reduced_motion(reduced));
    let memory = Arc::new(MemoryStore::in_memory()?);
    let engine = TurnEngine::new(
        provider.clone(),
        desktop.clone(),
        desktop.clone(),
        memory.clone(),
        SafetyPolicy::new("/home/user"),
        EngineConfig::default(),
    );
    let (assistant, signals) = Assistant::start(Setup {
        engine: Arc::new(engine),
        memory,
        voice: Arc::new(Recorded::saying("")),
        sharing: desktop,
        remembers_sharing: true,
        reviews_speech: false,
        page: None,
    });
    let (setup, setup_view) = watch::channel(fixtures::setup());
    let (setup_orders, mut quit) = mpsc::unbounded_channel();
    let links = Links {
        reduced_motion,
        assistant: assistant.view(),
        level: assistant.level(),
        signals,
        play: Box::new(|_| ()),
        orders: assistant.orders(),
        setup: setup_view,
        setup_orders,
        before_keys: Arc::new(|| ()),
        global_keys: None,
    };
    runtime.spawn(async move {
        let mut seen = assistant.view();
        let states = tokio::spawn(async move {
            while seen.changed().await.is_ok() {
                println!("bar: {}", seen.borrow_and_update().state.label());
            }
        });
        let orders = assistant.orders();
        // The scripted model needs its time to start.
        let work = async {
            sleep(Duration::from_secs(3)).await;
            let _ = orders.send(Order::ShareScreen(None));
            for request in requests {
                let (text, stops) = request.strip_prefix("stop:").map_or((request.as_str(), false), |text| (text, true));
                println!("request: {text}");
                let mut view = assistant.view();
                let _ = orders.send(Order::Submit(text.into()));
                let _ = view.wait_for(|view| matches!(view.state, AssistantState::Thinking { .. })).await;
                if stops {
                    sleep(Duration::from_millis(900)).await;
                    let _ = orders.send(Order::Stop);
                }
                let _ = view.wait_for(|view| view.state == AssistantState::Idle).await;
                sleep(Duration::from_millis(400)).await;
                println!("did: {:?}", desk.did());
                if stops {
                    let _ = orders.send(Order::ShareScreen(None));
                    let _ = view.wait_for(|view| view.sharing == SharingState::On).await;
                }
            }
            if stays {
                std::future::pending::<()>().await;
            }
        };
        let asked_to_quit = async {
            while let Some(order) = quit.recv().await {
                if matches!(order, SetupOrder::Quit) {
                    return;
                }
            }
        };
        tokio::select! {
            () = work => {}
            () = asked_to_quit => {}
        }
        states.abort();
        assistant.close().await;
        provider.shutdown().await;
        println!("closed");
        // This ends the interface.
        drop(setup);
    });
    shell::run(APP_ID, links)?;
    println!("quit");
    Ok(())
}
