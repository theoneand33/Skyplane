//! `skyplane-desktop` without a command: the assistant on the desktop.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
mod signals;
#[cfg(not(target_os = "linux"))]
mod window_keys;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "windows")]
use self::windows as system;
#[cfg(target_os = "linux")]
use linux as system;
#[cfg(target_os = "macos")]
use macos as system;

use crate::settings::SettingsFile;
use crate::setup::voices::{AllVoices, Choice};
use crate::setup::{End, Parts, Setup, shortcuts};
use crate::updates::Updater;
use crate::{Failure, folders, registry};
use cg_core::assistant::{self, Assistant, Order, Page, View};
use cg_core::engine::{EngineConfig, TurnEngine};
use cg_core::memory::MemoryStore;
use cg_desktop::apps::{Programs, System};
use cg_desktop::hotkeys::{Edge, Hotkey};
use cg_desktop::session::SharedDesktop;
use cg_desktop::sounds::Sounds;
use cg_providers::cli::SUBSCRIPTIONS;
use cg_ui::setup::{KeyChoice, SetupOrder, Shortcut};
use cg_ui::shell::{self, Links};
use std::sync::Arc;
use std::time::Duration;
use tokio::runtime::Runtime;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::timeout;

/// Set to 1, a text follows on "select all" of the same answer once the field is selected. An experiment.
const TYPES_OVER_ONCE_SELECTED: &str = "SKYPLANE_DESKTOP_TYPES_OVER_ONCE_SELECTED";
/// Set to 1, such a text goes to the field itself where that takes it. An experiment.
const SETS_TEXT: &str = "SKYPLANE_DESKTOP_SETS_TEXT";
/// How long letting go of the desktop may take.
const CLOSE_LIMIT: Duration = Duration::from_secs(5);

/// Returns when the user quits. Runs on the main thread.
pub fn run(runtime: &Runtime) -> Result<(), Failure> {
    let _guard = runtime.enter();
    shell::check()?;
    if !shell::claim(system::APP_ID) {
        // The one that is running shows its bar.
        return Ok(());
    }
    let settings = Arc::new(SettingsFile::open(folders::settings()));
    let updater = Arc::new(Updater::new()?);
    if settings.get().automatic_updates && runtime.block_on(updater.install_waiting()) {
        return Ok(updater.start()?);
    }
    let (links, ended) = runtime.block_on(start(settings, updater.clone()))?;
    let quit = links.setup_orders.clone();
    let shown = shell::run(system::APP_ID, links);
    // The desktop can end the interface too.
    let _ = quit.send(SetupOrder::Quit);
    let end = runtime.block_on(ended)?;
    match end {
        End::Quit => Ok(shown?),
        End::Replaced => Ok(updater.start()?),
    }
}

/// Starts everything but the interface. The task ends once nothing is held or shared any more.
async fn start(settings: Arc<SettingsFile>, updater: Arc<Updater>) -> Result<(Links, JoinHandle<End>), Failure> {
    system::prepare().await;

    let chosen = settings.get();
    let registry = Arc::new(registry(&chosen)?);
    let memory = Arc::new(MemoryStore::open(&folders::memory())?);
    let voices = Arc::new(AllVoices::new(registry.keys(), memory.clone(), &Choice::of(&chosen))?);
    let (wanted, wants) = watch::channel(shortcuts::chosen(&chosen));
    let (local, close_desktop) = system::desktop(&settings, &wants);
    // Jump until the first window reports the system preference.
    let (reduced_motion, reduced) = watch::channel(true);
    let (paused, pauses) = watch::channel(chosen.paused_apps.clone());
    let desktop = Arc::new(SharedDesktop::new(local, pauses.into()).with_reduced_motion(reduced));

    // The setup puts the user's own in its place before anything is asked of it.
    let any_provider = registry.provider(SUBSCRIPTIONS[0].id, None).await.ok_or("There is no model provider.")?;
    let is_on = |name| std::env::var_os(name).is_some_and(|value| value == "1");
    let (types_over_once_selected, sets_text) = (is_on(TYPES_OVER_ONCE_SELECTED), is_on(SETS_TEXT));
    let config = EngineConfig { types_over_once_selected, sets_text, ..EngineConfig::default() };
    let engine = TurnEngine::new(any_provider, desktop.clone(), desktop.clone(), memory.clone(), config);
    let engine = Arc::new(engine);
    engine.resume_last_task();
    let (assistant, signals) = Assistant::start(assistant::Setup {
        engine: engine.clone(),
        memory: memory.clone(),
        voice: voices.voice(),
        sharing: desktop,
        remembers_sharing: chosen.remembers_sharing,
        reviews_speech: chosen.reviews_speech,
        page: (!chosen.is_set_up).then_some(Page::Welcome),
    });

    let sounds = Sounds::default();
    let setup_sounds = sounds.clone();
    let (mut setup, setup_view) = Setup::new(Parts {
        settings,
        agents: registry,
        voices,
        memory,
        updates: updater,
        wanted,
        installed: Arc::new(|| System::default().applications()),
        paused,
        current_task: Box::new(move || engine.current_task().map(|task| task.id)),
        assistant: assistant.view(),
        assistant_orders: assistant.orders(),
        return_focus: Box::new(system::return_focus),
        play: Box::new(move |cue| setup_sounds.play(cue)),
        notify: Box::new(notify),
    });
    let (setup_orders, mut inbox) = mpsc::unbounded_channel();
    let (pressed, presses) = mpsc::unbounded_channel();
    let (global_keys, asked) = system::hotkeys(pressed, setup.shortcuts(), wants);
    let links = Links {
        reduced_motion,
        assistant: assistant.view(),
        level: assistant.level(),
        signals,
        play: Box::new(move |cue| sounds.play(cue)),
        orders: assistant.orders(),
        setup: setup_view,
        setup_orders,
        before_keys: Arc::new(system::before_keys),
        global_keys,
    };
    let hotkeys = pass_on(presses, assistant.orders(), assistant.view());
    // The system can wait for the user's answer. Other shortcuts work in the meantime.
    let hotkeys = tokio::spawn(async { tokio::join!(asked, hotkeys) });
    let asked_to_end = signals::asked_to_end()?;
    let ended = tokio::spawn(async move {
        let end = tokio::select! {
            end = setup.run(&mut inbox) => end,
            () = asked_to_end => End::Quit,
        };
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
        end
    });
    Ok((links, ended))
}

fn notify(message: String) {
    tokio::spawn(async move {
        if let Err(error) = System::default().notify("Skyplane", &message).await {
            eprintln!("{error}");
        }
    });
}

async fn pass_on(
    mut presses: mpsc::UnboundedReceiver<(Hotkey, Edge)>,
    orders: mpsc::UnboundedSender<Order>,
    view: watch::Receiver<View>,
) {
    while let Some((key, edge)) = presses.recv().await {
        let page = view.borrow().page;
        if let Some(order) = order(key, edge, page)
            && orders.send(order).is_err()
        {
            return;
        }
    }
}

fn name(key: Hotkey) -> &'static str {
    match key {
        Hotkey::Voice => "Voice",
        Hotkey::Composer => "Type",
        Hotkey::Stop => "Stop",
        Hotkey::Repeat => "Repeat",
    }
}

/// A shortcut whose keys the user can change here. `shown` is how to show them.
fn changeable(key: Hotkey, keys: String, shown: String, is_granted: bool) -> Shortcut {
    Shortcut { key, name: name(key), keys: shown, choice: Some(KeyChoice { keys, is_granted }) }
}

fn order(key: Hotkey, edge: Edge, page: Option<Page>) -> Option<Order> {
    Some(match (key, edge) {
        (Hotkey::Voice, Edge::Pressed { release_follows }) => Order::PressTalk { release_follows },
        (Hotkey::Voice, Edge::Released { held }) => Order::ReleaseTalk { held },
        // Its action can follow at once, and would meet the keys that are still held.
        (Hotkey::Repeat, Edge::Pressed { release_follows: true }) => return None,
        (Hotkey::Repeat, _) => Order::Repeat,
        (_, Edge::Released { .. }) => return None,
        (Hotkey::Composer, _) if page == Some(Page::Composer) => Order::CloseFromKeyboard,
        (Hotkey::Composer, _) => Order::Open(Page::Composer),
        (Hotkey::Stop, _) => Order::Stop,
    })
}

#[test]
fn composer_shortcut_dismisses_only_the_composer() {
    let press = |page| order(Hotkey::Composer, Edge::Pressed { release_follows: true }, Some(page));
    assert!(matches!(press(Page::Composer), Some(Order::CloseFromKeyboard)));
    assert!(matches!(press(Page::Memory), Some(Order::Open(Page::Composer))));
    assert!(order(Hotkey::Composer, Edge::Released { held: Duration::ZERO }, Some(Page::Composer)).is_none());
}

#[test]
fn the_last_instruction_is_repeated_once_the_key_is_up() {
    let on = |edge| order(Hotkey::Repeat, edge, None);
    assert!(on(Edge::Pressed { release_follows: true }).is_none());
    assert!(matches!(on(Edge::Released { held: Duration::ZERO }), Some(Order::Repeat)));
    assert!(matches!(on(Edge::Pressed { release_follows: false }), Some(Order::Repeat)), "no release would come");
}
