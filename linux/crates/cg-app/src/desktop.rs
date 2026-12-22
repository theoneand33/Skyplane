//! `cloudglide` without a command: the assistant on the desktop.

mod entry;

use crate::settings::SettingsFile;
use crate::setup::{Parts, Setup, ShortcutsSender};
use crate::{Failure, folders, registry};
use cg_core::assistant::{self, Assistant, Order, Page, View};
use cg_core::engine::{EngineConfig, TurnEngine};
use cg_core::memory::MemoryStore;
use cg_core::safety::SafetyPolicy;
use cg_desktop::hotkeys::{self, Hotkey, Hotkeys};
use cg_desktop::local::{LocalDesktop, return_focus};
use cg_desktop::portal::{self, APP_ID};
use cg_desktop::session::SharedDesktop;
use cg_desktop::sounds::Sounds;
use cg_providers::cli::SUBSCRIPTIONS;
use cg_speech::models::VoiceModel;
use cg_speech::voice::LocalVoice;
use cg_ui::setup::{SetupOrder, Shortcut};
use cg_ui::shell::{self, Links};
use std::sync::Arc;
use std::time::Duration;
use tokio::runtime::Runtime;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::timeout;

/// How long letting go of the desktop may take.
const CLOSE_LIMIT: Duration = Duration::from_secs(5);

/// Returns when the user quits. Runs on the main thread.
pub fn run(runtime: &Runtime) -> Result<(), Failure> {
    let _guard = runtime.enter();
    shell::check()?;
    if !shell::claim(APP_ID) {
        // The one that is running shows its bar.
        return Ok(());
    }
    let (links, ended) = runtime.block_on(start())?;
    let quit = links.setup_orders.clone();
    let shown = shell::run(APP_ID, links);
    // The desktop can end the interface too.
    let _ = quit.send(SetupOrder::Quit);
    runtime.block_on(ended)?;
    Ok(shown?)
}

/// Starts everything but the interface. The task ends once nothing is held or shared any more.
async fn start() -> Result<(Links, JoinHandle<()>), Failure> {
    // Without a name the desktop grants no shortcuts. The rest works.
    if let Err(error) = entry::program().and_then(|program| entry::install(&folders::data(), APP_ID, &program)) {
        eprintln!("The entry in the application menu cannot be written: {error}");
    }
    if let Err(error) = portal::register().await {
        eprintln!("{error}");
    }

    let settings = Arc::new(SettingsFile::open(folders::settings()));
    let chosen = settings.get();
    let registry = Arc::new(registry(&chosen)?);
    let memory = Arc::new(MemoryStore::open(&folders::memory())?);
    let voice = Arc::new(LocalVoice::new(folders::models(), VoiceModel::find(chosen.voice.as_deref())));
    let kept = settings.clone();
    let local = LocalDesktop::new(chosen.restore_token, move |token| {
        kept.change(|settings| settings.restore_token = Some(token.to_owned()));
    });
    let close_desktop = local.closer();
    let desktop = Arc::new(SharedDesktop::new(local));

    // The setup puts the user's own in its place before anything is asked of it.
    let any_provider = registry.provider(SUBSCRIPTIONS[0].id, None).await.ok_or("There is no model provider.")?;
    let safety = SafetyPolicy::new(folders::home());
    let engine = TurnEngine::new(any_provider, desktop.clone(), desktop.clone(), memory.clone(), safety, EngineConfig::default());
    let engine = Arc::new(engine);
    engine.resume_last_task();
    let (assistant, signals) = Assistant::start(assistant::Setup {
        engine: engine.clone(),
        voice: voice.clone(),
        sharing: desktop,
        remembers_sharing: chosen.remembers_sharing,
        page: (!chosen.is_set_up).then_some(Page::Welcome),
    });

    let sounds = Sounds::default();
    let setup_sounds = sounds.clone();
    let (mut setup, setup_view) = Setup::new(Parts {
        settings,
        agents: registry,
        voices: voice,
        memory,
        current_task: Box::new(move || engine.current_task().map(|task| task.id)),
        assistant: assistant.view(),
        assistant_orders: assistant.orders(),
        return_focus: Box::new(|| {
            // If the desktop refuses, the user clicks on their window.
            tokio::spawn(return_focus());
        }),
        play: Box::new(move |cue| setup_sounds.play(cue)),
    });
    let (setup_orders, mut inbox) = mpsc::unbounded_channel();
    let links = Links {
        assistant: assistant.view(),
        level: assistant.level(),
        signals,
        play: Box::new(move |cue| sounds.play(cue)),
        orders: assistant.orders(),
        setup: setup_view,
        setup_orders,
    };
    let hotkeys = tokio::spawn(follow_hotkeys(assistant.orders(), assistant.view(), setup.shortcuts()));
    let (mut terminate, mut interrupt) = (signal(SignalKind::terminate())?, signal(SignalKind::interrupt())?);
    let ended = tokio::spawn(async move {
        tokio::select! {
            () = setup.run(&mut inbox) => {}
            _ = terminate.recv() => {}
            _ = interrupt.recv() => {}
        }
        hotkeys.abort();
        let close = async {
            assistant.close().await;
            tokio::join!(setup.close(), close_desktop);
        };
        if timeout(CLOSE_LIMIT, close).await.is_err() {
            eprintln!("The desktop did not answer in time.");
        }
        // This ends the interface.
        drop(setup);
    });
    Ok((links, ended))
}

/// Follows the shortcuts of the desktop's portal and those of `cloudglide press`. The portal can wait for
/// the user's answer, and the others work in the meantime.
async fn follow_hotkeys(orders: mpsc::UnboundedSender<Order>, view: watch::Receiver<View>, shortcuts: ShortcutsSender) {
    let (pressed, mut presses) = mpsc::unbounded_channel();
    let from_commands = async {
        let bus = zbus::Connection::session().await?;
        hotkeys::receive(&bus, pressed.clone()).await?;
        // It answers for as long as the connection is there.
        std::future::pending::<zbus::Result<()>>().await
    };
    let from_commands = async {
        if let Err(error) = from_commands.await {
            eprintln!("`cloudglide press` will not work: {error}");
        }
    };
    let pass_on = async {
        while let Some(key) = presses.recv().await {
            let page = view.borrow().page;
            if orders.send(order(key, page)).is_err() {
                return;
            }
        }
    };
    tokio::join!(follow_portal(pressed.clone(), shortcuts), from_commands, pass_on);
}

async fn follow_portal(pressed: mpsc::UnboundedSender<Hotkey>, shortcuts: ShortcutsSender) {
    let mut hotkeys = match Hotkeys::bind().await {
        Ok(hotkeys) => hotkeys,
        Err(error) => return eprintln!("The desktop grants no global shortcuts: {error}"),
    };
    let shown = hotkeys.triggers.iter().map(|(key, keys)| Shortcut { name: name(*key), keys: keys.clone() });
    shortcuts.send(shown.collect());
    while let Some(key) = hotkeys.next().await {
        if pressed.send(key).is_err() {
            return;
        }
    }
    shortcuts.send(Vec::new());
}

fn name(key: Hotkey) -> &'static str {
    match key {
        Hotkey::Voice => "Voice",
        Hotkey::Composer => "Type",
        Hotkey::Stop => "Stop",
    }
}

fn order(key: Hotkey, page: Option<Page>) -> Order {
    match key {
        Hotkey::Voice => Order::ToggleVoice,
        Hotkey::Composer if page == Some(Page::Composer) => Order::Close,
        Hotkey::Composer => Order::Open(Page::Composer),
        Hotkey::Stop => Order::Stop,
    }
}
