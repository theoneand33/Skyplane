//! The windows on the desktop: the bar's, one for the ink on every screen, and the tray icon.
//!
//! All are layer-shell surfaces. The bar's window covers the part of its screen without panels and
//! takes the pointer only where the bar is, so moving the bar never moves a window. An ink window
//! covers its whole screen, lets every click through, and exists only while there is something to see.

use crate::bar::{self, Bar};
use crate::ink::{self, Ink};
use crate::mark;
use crate::placement::{self, nearest_screen};
use crate::setup::{SetupOrder, SetupView};
use cg_core::assistant::{Cue, Order, Page, Signal, View};
use cg_core::coordinates::ImageMapping;
use cg_core::models::{Point2D, Rect2D};
use rune::{
    App, AppHandle, AppSpec, Availability, Display, DisplayTarget, ExclusiveZone, KeyPolicy, OverlayHandle, OverlayInput,
    OverlayOptions, OverlayPlacement, OverlaySpec, RunOptions, Tray, TrayEvent, TrayIcon, TrayItem, TraySpec, WindowSpec,
};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tokio::sync::{mpsc, watch};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::{Connection, Dispatch, QueueHandle};

/// What the interface shows, and where it sends what the user wants.
pub struct Links {
    pub assistant: watch::Receiver<View>,
    pub level: watch::Receiver<f32>,
    pub signals: mpsc::UnboundedReceiver<Signal>,
    /// Plays a sound and returns at once.
    pub play: Box<dyn Fn(Cue) + Send>,
    pub orders: mpsc::UnboundedSender<Order>,
    /// The interface ends when the sender is dropped.
    pub setup: watch::Receiver<SetupView>,
    pub setup_orders: mpsc::UnboundedSender<SetupOrder>,
}

#[derive(Debug, thiserror::Error)]
pub enum ShellError {
    #[error("Cloudglide needs a Wayland session, such as KDE Plasma 6. There is none here.")]
    NoWayland,
    #[error("This desktop cannot show Cloudglide's bar: it lacks the layer-shell protocol. Use KDE Plasma 6.")]
    NoLayerShell,
    #[error("The interface stopped: {0}")]
    Stopped(String),
}

/// Makes this the only running Cloudglide. False if there is one already; its bar shows itself then.
pub fn claim(app_id: &str) -> bool {
    rune::single_instance(app_id)
}

/// Whether the desktop can show the windows.
pub fn check() -> Result<(), ShellError> {
    struct Probe;
    impl Dispatch<WlRegistry, GlobalListContents> for Probe {
        fn event(
            _: &mut Self,
            _: &WlRegistry,
            _: wl_registry::Event,
            _: &GlobalListContents,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }
    let connection = Connection::connect_to_env().map_err(|_| ShellError::NoWayland)?;
    let (globals, _) = registry_queue_init::<Probe>(&connection).map_err(|_| ShellError::NoWayland)?;
    let has_layers = globals.contents().with_list(|list| list.iter().any(|global| global.interface == "zwlr_layer_shell_v1"));
    if has_layers { Ok(()) } else { Err(ShellError::NoLayerShell) }
}

/// Shows the interface until [`Links::setup`] ends. Runs on the main thread, inside a Tokio runtime.
pub fn run(app_id: &str, links: Links) -> Result<(), ShellError> {
    check()?;
    rune::set_app_id(app_id);
    // Without this Rune would end the whole process by itself.
    rune::orderly_exit();
    let runtime = tokio::runtime::Handle::current();
    let app_id = app_id.to_owned();
    let windows = move |displays: &[Display]| {
        let _guard = runtime.enter();
        vec![WindowSpec::from_app("host", start(&app_id, displays, links))]
    };
    // The command line is Cloudglide's own.
    rune::try_run_windows_with_args(RunOptions { accessory: true }, [], windows).map_err(ShellError::Stopped)
}

/// Rune wants an ordinary application behind the surfaces. It has no window.
type Host = App<Option<OverlayHandle<Bar>>>;

fn start(app_id: &str, displays: &[Display], links: Links) -> Host {
    let mut host: Host = App::new(AppSpec::new("Cloudglide", (1.0, 1.0), || None, |_, _| rune::el())).windowless();
    let bar = Bar::new(
        links.assistant.borrow().clone(),
        links.setup.borrow().clone(),
        links.orders.clone(),
        links.setup_orders.clone(),
    );
    let screen = links.setup.borrow().screen.clone();
    let bar = host.overlay(bar_window(target(displays.get(bar_screen(displays, screen.as_deref())))), bar);
    let window = bar.clone();
    bar.update(move |bar, _| bar.attach(window));
    let screens = Screens {
        host: host.handle(),
        bar: bar.clone(),
        displays: Vec::new(),
        inks: Vec::new(),
        bar_on: 0,
        wanted: screen,
        current: 0,
    };
    let stage = Stage(Arc::new(Mutex::new(screens)));
    stage.set_up(displays);
    match tray(app_id, &bar, &links) {
        // The icon goes with the process.
        Ok(tray) => std::mem::forget(tray),
        Err(error) => eprintln!("There is no tray icon: {error}"),
    }
    follow(links, bar.clone(), stage.clone(), host.handle());
    host.with_state(Some(bar))
        .on_reopen(|bar, _, _| {
            if let Some(bar) = bar {
                bar.update(|bar, _| bar.reveal());
            }
            true
        })
        .on_displays(move |_, displays| stage.set_up(displays))
}

/// Passes on what the assistant and the setup report.
fn follow(links: Links, bar: OverlayHandle<Bar>, stage: Stage, host: AppHandle<Option<OverlayHandle<Bar>>>) {
    let Links { mut assistant, mut level, mut signals, play, mut setup, .. } = links;
    let window = bar.clone();
    tokio::spawn(async move {
        while assistant.changed().await.is_ok() {
            let view = assistant.borrow_and_update().clone();
            window.update(|bar, tx| bar.show(view, tx));
        }
    });
    let window = bar.clone();
    tokio::spawn(async move {
        while level.changed().await.is_ok() {
            let level = *level.borrow_and_update();
            window.update(move |bar, tx| bar.hear(level, tx));
        }
    });
    let (window, screens) = (bar.clone(), stage.clone());
    tokio::spawn(async move {
        while setup.changed().await.is_ok() {
            let view = setup.borrow_and_update().clone();
            screens.use_screen(view.screen.as_ref());
            window.update(|bar, tx| bar.show_setup(view, tx));
        }
        host.quit();
    });
    tokio::spawn(async move {
        while let Some(signal) = signals.recv().await {
            match signal {
                Signal::Draft(text) => bar.update(|bar, _| bar.draft(text)),
                Signal::Cue(cue) => play(cue),
                signal => stage.show(signal),
            }
        }
    });
}

// The bar

fn bar_screen(displays: &[Display], wanted: Option<&str>) -> usize {
    let screens: Vec<_> = displays.iter().map(|display| (display.name.as_deref(), display.primary)).collect();
    placement::bar_screen(&screens, wanted)
}

fn target(display: Option<&Display>) -> DisplayTarget {
    display.and_then(|display| display.id.clone()).map_or(DisplayTarget::Primary, DisplayTarget::Id)
}

fn bar_window(display: DisplayTarget) -> OverlaySpec<Bar> {
    let options = OverlayOptions {
        placement: Some(OverlayPlacement::FullScreen),
        display,
        input: OverlayInput::Regions,
        // Not `Exclusive`: signing in to an agent means typing elsewhere while a page is open.
        keys: KeyPolicy::OnDemand,
        ..OverlayOptions::default()
    };
    OverlaySpec::new("cloudglide-bar", (1.0, 1.0), bar::view)
        .interactive(true)
        .options(options)
        .exclusive_zone(ExclusiveZone::None)
        .poll(Bar::poll)
        .on_key(Bar::key)
        .on_availability(|bar, availability, _| {
            if availability == Availability::Unavailable {
                bar.restore();
            }
        })
}

impl bar::Window for OverlayHandle<Bar> {
    fn take_keys(&self, take: bool) {
        if take { self.request_keys() } else { self.release_keys() }
    }

    fn show(&self) {
        OverlayHandle::show(self);
    }

    fn hide(&self) {
        OverlayHandle::hide(self);
    }
}

// The ink

/// The screens and what is drawn on them.
#[derive(Clone)]
struct Stage(Arc<Mutex<Screens>>);

struct Screens {
    host: AppHandle<Option<OverlayHandle<Bar>>>,
    bar: OverlayHandle<Bar>,
    displays: Vec<Display>,
    /// In the order of the displays.
    inks: Vec<Screen>,
    /// The screen the bar is on, and the name of the one the user wants it on.
    bar_on: usize,
    wanted: Option<String>,
    /// Where the last thing was drawn, or the bar is.
    current: usize,
}

struct Screen {
    bounds: Rect2D,
    ink: OverlayHandle<Ink>,
}

impl Stage {
    fn lock(&self) -> MutexGuard<'_, Screens> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Covers these displays. What was drawn on others is gone.
    fn set_up(&self, displays: &[Display]) {
        let mut screens = self.lock();
        for old in screens.inks.drain(..) {
            old.ink.close();
        }
        for display in displays {
            let [x, y, width, height] = display.native_bounds();
            let ink = ink_window(&screens.host, target(Some(display)), (width as f32, height as f32));
            screens.inks.push(Screen { bounds: Rect2D::new(x, y, width, height), ink });
        }
        screens.displays = displays.to_vec();
        let names = displays.iter().filter_map(|display| display.name.clone()).collect();
        screens.bar.update(|bar, _| bar.show_screens(names));
        screens.place_bar();
    }

    /// Moves the bar to the screen the user wants it on.
    fn use_screen(&self, wanted: Option<&String>) {
        let mut screens = self.lock();
        if screens.wanted.as_ref() != wanted {
            screens.wanted = wanted.cloned();
            screens.place_bar();
        }
    }

    fn show(&self, signal: Signal) {
        let mut screens = self.lock();
        match signal {
            Signal::Point { at, label } => {
                let screen = screens.nearest(at);
                let bounds = screens.inks.get(screen).map(|screen| screen.bounds).unwrap_or_default();
                let at = [(at.x - bounds.x) as f32, (at.y - bounds.y) as f32];
                screens.change(screen, move |ink, now| ink.point(at, &label, now));
            }
            Signal::Clicked => screens.change(screens.current, Ink::click),
            Signal::Drawings { drawings, display, image_size: (image_width, image_height) } => {
                let bounds = display.bounds;
                let middle = Point2D::new(bounds.x + bounds.width / 2.0, bounds.y + bounds.height / 2.0);
                let screen = screens.nearest(middle);
                screens.change(screen, move |ink, now| {
                    ink.draw(&drawings, &ImageMapping { image_width, image_height, display: &display }, now);
                });
            }
            Signal::Say(text) => screens.change(screens.current, move |ink, now| ink.say(&text, now)),
            Signal::Clear => {
                for screen in 0..screens.inks.len() {
                    screens.change(screen, |ink, _| ink.clear());
                }
                screens.current = screens.bar_on;
            }
            // They are not for the ink.
            Signal::Draft(_) | Signal::Cue(_) => {}
        }
    }
}

impl Screens {
    fn place_bar(&mut self) {
        self.bar_on = bar_screen(&self.displays, self.wanted.as_deref());
        self.current = self.bar_on;
        self.bar.set_display(target(self.displays.get(self.bar_on)));
        // A window on a screen that is gone has to be made again.
        self.bar.update(|bar, _| bar.restore());
    }

    /// The screen that shows `point`. What follows is drawn there too.
    fn nearest(&mut self, point: Point2D) -> usize {
        let bounds: Vec<_> = self.inks.iter().map(|screen| screen.bounds).collect();
        self.current = nearest_screen(&bounds, point);
        self.current
    }

    fn change(&self, screen: usize, change: impl FnOnce(&mut Ink, f64) + Send + 'static) {
        let Some(Screen { ink, .. }) = self.inks.get(screen) else { return };
        let (ink, has_bar) = (ink.clone(), screen == self.bar_on);
        // By way of the bar's window, which knows where the bar is.
        self.bar.update_if(move |bar, _| {
            let (free, place) = bar.place();
            ink.update(move |ink, tx| {
                if has_bar && free.0 > 0.0 {
                    ink.keep_clear(free, place);
                }
                let now = tx.clock();
                change(ink, now);
                ink.poll(now, tx);
            });
            false
        });
    }
}

fn ink_window(host: &AppHandle<Option<OverlayHandle<Bar>>>, display: DisplayTarget, size: (f32, f32)) -> OverlayHandle<Ink> {
    let window = host.overlay(move || {
        let options = OverlayOptions {
            placement: Some(OverlayPlacement::FullScreen),
            display,
            input: OverlayInput::None,
            ..OverlayOptions::default()
        };
        let spec = OverlaySpec::new("cloudglide-ink", size, ink::view)
            .options(options)
            // Over the panels too: they can be what Cloudglide points at.
            .exclusive_zone(ExclusiveZone::Ignore)
            .poll(Ink::poll)
            .on_availability(|ink, availability, _| {
                if availability == Availability::Unavailable {
                    ink.restore();
                }
            });
        (spec, Ink::new(size))
    });
    let own = window.clone();
    window.update(move |ink, _| ink.attach(move |visible| if visible { own.show() } else { own.hide() }));
    window
}

// The tray

fn tray(app_id: &str, bar: &OverlayHandle<Bar>, links: &Links) -> Result<Tray, rune::TrayError> {
    const SIDE: u32 = 64;
    let item = |id: &str, label: &str| TrayItem::Action { id: id.into(), label: label.into(), enabled: true };
    let menu = vec![
        item("show", "Show the bar"),
        item("talk", "Talk"),
        item("type", "Type"),
        item("settings", "Settings"),
        TrayItem::Separator,
        item("quit", "Quit"),
    ];
    let spec =
        TraySpec::new(app_id, "Cloudglide", TrayIcon::rgba(SIDE, SIDE, mark::pixels(SIDE))).tooltip("Cloudglide").menu(menu);
    let (bar, orders, setup_orders) = (bar.clone(), links.orders.clone(), links.setup_orders.clone());
    Tray::new(spec, move |event| {
        // The receivers are gone only while the program ends.
        let _ = match event {
            TrayEvent::Menu(id) => match id.as_str() {
                "talk" => orders.send(Order::ToggleVoice).is_ok(),
                "type" => orders.send(Order::Open(Page::Composer)).is_ok(),
                "settings" => orders.send(Order::Open(Page::Agent)).is_ok(),
                "quit" => setup_orders.send(SetupOrder::Quit).is_ok(),
                _ => {
                    bar.update(|bar, _| bar.reveal());
                    true
                }
            },
            TrayEvent::Activate { .. } => {
                bar.update(|bar, _| bar.reveal());
                true
            }
            _ => true,
        };
    })
}
