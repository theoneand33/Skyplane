//! The windows on the desktop: the bar's, one for the ink on every screen, and the tray icon.
//!
//! All are layer-shell surfaces. The bar's window covers the part of its screen without panels and
//! takes the pointer only where the bar is, so moving the bar never moves a window. An ink window
//! covers its whole screen, lets every click through, and exists only while there is something to see.
//!
//! GNOME has no layer-shell. There the bar and the ink are on XWayland, where nothing can take the keys,
//! so the bar's pages open in a window of their own.
//!
//! On macOS and Windows they are above all other windows, and can do the same as layer-shell surfaces.

#[cfg(not(target_os = "linux"))]
mod panels;
#[cfg(target_os = "linux")]
mod wayland;

#[cfg(not(target_os = "linux"))]
pub use panels::check;
#[cfg(not(target_os = "linux"))]
use panels::{bar_area, give_back_keys, has_layers, hide_from_pictures, units_per_point};
#[cfg(target_os = "linux")]
pub use wayland::check;
#[cfg(target_os = "linux")]
use wayland::{bar_area, give_back_keys, has_layers, hide_from_pictures, units_per_point};

use crate::bar::{self, Bar, Part};
use crate::ink::{self, Ink};
use crate::mark;
use crate::placement::{self, nearest_screen};
use crate::setup::{SetupOrder, SetupView};
use cg_core::assistant::{Cue, Order, Page, SharingState, Signal, View};
use cg_core::coordinates::ImageMapping;
use cg_core::hotkey::{Hotkey, Wanted};
use cg_core::models::{DisplayDescriptor, Point2D, Rect2D};
use rune::{
    App, AppHandle, AppSpec, Availability, Display, DisplayTarget, ExclusiveZone, GlobalShortcutEvent, KeyPolicy, OverlayHandle,
    OverlayInput, OverlayOptions, OverlayPlacement, OverlaySpec, RunOptions, Shortcut, ShortcutId, ShortcutPhase, Tray,
    TrayEvent, TrayIcon, TrayItem, TraySpec, Tx, WindowHandle, WindowOptions, WindowSpec,
};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tokio::sync::{mpsc, watch};

/// What the interface shows, and where it sends what the user wants.
pub struct Links {
    pub reduced_motion: watch::Sender<bool>,
    pub assistant: watch::Receiver<View>,
    pub level: watch::Receiver<f32>,
    pub signals: mpsc::UnboundedReceiver<Signal>,
    /// Plays a sound and returns at once.
    pub play: Box<dyn Fn(Cue) + Send>,
    pub orders: mpsc::UnboundedSender<Order>,
    /// The interface ends when the sender is dropped.
    pub setup: watch::Receiver<SetupView>,
    pub setup_orders: mpsc::UnboundedSender<SetupOrder>,
    /// Called on the interface's own thread right before the bar asks for the keyboard. Windows gives it only to
    /// the program with the latest input, and the user may be typing elsewhere.
    pub before_keys: Arc<dyn Fn() + Send + Sync>,
    /// Global shortcuts, where it is a window that has to ask for them.
    pub global_keys: Option<GlobalKeys>,
}

pub struct GlobalKeys {
    /// They are asked for anew whenever this changes.
    pub wanted: watch::Receiver<Wanted>,
    /// Told true when the key goes down, and false when it goes up.
    pub changed: Arc<dyn Fn(Hotkey, bool) + Send + Sync>,
    /// Told each time what became of the wanted keys, unless there were none.
    pub answered: Box<dyn Fn(Vec<Answer>) + Send>,
}

pub struct Answer {
    pub key: Hotkey,
    /// As they were wanted.
    pub keys: String,
    /// The keys as the system writes them.
    pub shown: String,
    pub is_granted: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum ShellError {
    #[error("Skyplane needs a desktop with Wayland. There is none here.")]
    NoWayland,
    #[error("This desktop cannot show Skyplane's bar: it has neither the layer-shell protocol nor XWayland. Install XWayland.")]
    NoBar,
    #[error("The interface stopped: {0}")]
    Stopped(String),
}

/// Makes this the only running Skyplane. False if there is one already; its bar shows itself then.
pub fn claim(app_id: &str) -> bool {
    rune::single_instance(app_id)
}

/// Shows the interface until [`Links::setup`] ends. Runs on the main thread, inside a Tokio runtime.
pub fn run(app_id: &str, links: Links) -> Result<(), ShellError> {
    check()?;
    let has_layers = has_layers()?;
    rune::set_app_id(app_id);
    // Without this Rune would end the whole process by itself.
    rune::orderly_exit();
    let runtime = tokio::runtime::Handle::current();
    let app_id = app_id.to_owned();
    let windows = move |displays: &[Display]| {
        let _guard = runtime.enter();
        vec![WindowSpec::from_app("host", start(&app_id, displays, links, has_layers))]
    };
    // The command line is Skyplane's own.
    rune::try_run_windows_with_args(RunOptions { accessory: true }, [], windows).map_err(ShellError::Stopped)
}

/// Rune wants an ordinary application behind the surfaces. It has no window.
type Host = App<Option<Bars>>;

fn start(app_id: &str, displays: &[Display], links: Links, has_layers: bool) -> Host {
    let mut host: Host = App::new(AppSpec::new("Skyplane", (1.0, 1.0), || None, |_, _| rune::el())).windowless();
    let new = |part| {
        let (assistant, setup) = (links.assistant.borrow().clone(), links.setup.borrow().clone());
        Bar::new(part, assistant, setup, links.orders.clone(), links.setup_orders.clone())
            .with_reduced_motion(links.reduced_motion.clone())
    };
    let screen = links.setup.borrow().screen.clone();
    let display = target(displays.get(bar_screen(displays, screen.as_deref())));
    let bar = if has_layers {
        // Sway takes the keys away from a bar again unless it is `Exclusive` or was clicked.
        let keys = if std::env::var_os("SWAYSOCK").is_some() { KeyPolicy::Exclusive } else { KeyPolicy::OnDemand };
        let bar = host.overlay(bar_window(display, keys), new(Part::Whole));
        attach(&bar, keys, &links.before_keys);
        Bars { bar, page: None }
    } else {
        let bar = host.overlay(bar_window(display, KeyPolicy::None), new(Part::Compact));
        attach(&bar, KeyPolicy::None, &links.before_keys);
        let (page, window) = host.window(page_window(new(Part::Page)));
        page.update(move |bar, _| bar.attach(PageWindow(window)));
        Bars { bar, page: Some(page) }
    };
    let screens = Screens {
        host: host.handle(),
        bar: bar.clone(),
        displays: Vec::new(),
        inks: Vec::new(),
        is_shared: false,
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
                bar.update(Bar::reveal);
            }
            true
        })
        .on_displays(move |_, displays| stage.set_up(displays))
}

/// Passes on what the assistant and the setup report.
fn follow(links: Links, bar: Bars, stage: Stage, host: AppHandle<Option<Bars>>) {
    let Links { mut assistant, mut level, mut signals, play, mut setup, global_keys, .. } = links;
    if let Some(keys) = global_keys {
        ask_for(keys, host.clone());
    }
    let (window, screens) = (bar.clone(), stage.clone());
    tokio::spawn(async move {
        while assistant.changed().await.is_ok() {
            let view = assistant.borrow_and_update().clone();
            screens.share(view.sharing != SharingState::Off);
            window.update(move |bar, tx| bar.show(view.clone(), tx));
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
            let (screens, screen) = (screens.clone(), view.screen.clone());
            // Only the interface's own thread knows how much of a screen is free.
            host.update(move |_, _| screens.use_screen(screen.as_ref()));
            window.update(move |bar, tx| bar.show_setup(view.clone(), tx));
        }
        host.quit();
    });
    tokio::spawn(async move {
        while let Some(signal) = signals.recv().await {
            match signal {
                Signal::Draft(text) => bar.update(move |bar, _| bar.draft(text.clone())),
                Signal::Heard(text) => bar.update(move |bar, _| bar.heard(&text)),
                Signal::Sent(text) => bar.update(move |bar, _| bar.sent(&text)),
                Signal::Cue(cue) => play(cue),
                signal => stage.show(signal),
            }
        }
    });
}

/// Asks the system for the wanted keys, now and whenever they change.
fn ask_for(keys: GlobalKeys, host: AppHandle<Option<Bars>>) {
    let GlobalKeys { mut wanted, changed, answered } = keys;
    let asked = Arc::new(Mutex::new(Asked { host: host.clone(), changed, answered, given: Vec::new() }));
    tokio::spawn(async move {
        loop {
            let (now, asked) = (wanted.borrow_and_update().clone(), asked.clone());
            // Only the interface's own thread, once it is going, can ask.
            host.update(move |_, _| asked.lock().unwrap_or_else(PoisonError::into_inner).ask(now));
            if wanted.changed().await.is_err() {
                return;
            }
        }
    });
}

/// The keys that the system has given.
struct Asked {
    host: AppHandle<Option<Bars>>,
    changed: Arc<dyn Fn(Hotkey, bool) + Send + Sync>,
    answered: Box<dyn Fn(Vec<Answer>) + Send>,
    given: Vec<ShortcutId>,
}

impl Asked {
    fn ask(&mut self, wanted: Wanted) {
        for id in self.given.drain(..) {
            if let Err(error) = self.host.unregister_shortcut(id) {
                eprintln!("The system does not take back a shortcut: {error}");
            }
        }
        let mut answers = Vec::new();
        for (key, keys) in wanted {
            let changed = self.changed.clone();
            let told = move |event: GlobalShortcutEvent| changed(key, event.phase == ShortcutPhase::Pressed);
            let shortcut = keys.parse::<Shortcut>();
            let shown = shortcut.as_ref().map_or_else(|_| keys.clone(), shown);
            let registered =
                shortcut.and_then(|shortcut| self.host.register_hold_shortcut(shortcut, move |_, event, _| told(event)));
            let is_granted = registered.is_ok();
            match registered {
                Ok(id) => self.given.push(id),
                Err(error) => eprintln!("The system does not give the shortcut {keys}: {error}"),
            }
            answers.push(Answer { key, keys, shown, is_granted });
        }
        if !answers.is_empty() {
            (self.answered)(answers);
        }
    }
}

/// The keys as the system writes them: "⇧⌘J" on macOS and "Ctrl+Shift+J" elsewhere.
fn shown(shortcut: &Shortcut) -> String {
    shortcut.keycaps().join(if cfg!(target_os = "macos") { "" } else { "+" })
}

// The bar

/// The windows of the bar. Every one of them is told everything.
#[derive(Clone)]
struct Bars {
    bar: OverlayHandle<Bar>,
    page: Option<AppHandle<Bar>>,
}

impl Bars {
    fn has_layers(&self) -> bool {
        self.page.is_none()
    }

    fn update(&self, change: impl Fn(&mut Bar, &mut Tx) + Clone + Send + 'static) {
        if let Some(page) = &self.page {
            page.update(change.clone());
        }
        self.bar.update(change);
    }
}

fn bar_screen(displays: &[Display], wanted: Option<&str>) -> usize {
    let screens: Vec<_> = displays.iter().map(|display| (display.name.as_deref(), display.primary)).collect();
    placement::bar_screen(&screens, wanted)
}

fn target(display: Option<&Display>) -> DisplayTarget {
    display.and_then(|display| display.id.clone()).map_or(DisplayTarget::Primary, DisplayTarget::Id)
}

/// The part of a screen that a window covers, from `top` down. Layer-shell itself keeps clear of the
/// panels, or not, as each window asks. On XWayland a window that covers a whole screen would hide GNOME's
/// panel and its notifications, so one line stays free.
fn covering(display: Option<&Display>, top: f32, has_layers: bool) -> OverlayPlacement {
    match display {
        Some(display) if !has_layers => {
            let [_, _, width, height] = display.native_bounds();
            OverlayPlacement::Rect { x: 0.0, y: top, width: width as f32, height: height as f32 - top.max(1.0) }
        }
        _ => OverlayPlacement::FullScreen,
    }
}

fn bar_window(display: DisplayTarget, keys: KeyPolicy) -> OverlaySpec<Bar> {
    let options = OverlayOptions {
        placement: Some(OverlayPlacement::FullScreen),
        display,
        input: OverlayInput::Regions,
        keys,
        xwayland_input: true,
        ..OverlayOptions::default()
    };
    OverlaySpec::new("skyplane-desktop-bar", (1.0, 1.0), bar::view)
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

fn attach(bar: &OverlayHandle<Bar>, keys: KeyPolicy, before_keys: &Arc<dyn Fn() + Send + Sync>) {
    let own = BarWindow { handle: bar.clone(), keys, before_keys: before_keys.clone() };
    bar.update(move |bar, _| bar.attach(own));
}

struct BarWindow {
    handle: OverlayHandle<Bar>,
    keys: KeyPolicy,
    before_keys: Arc<dyn Fn() + Send + Sync>,
}

impl bar::Window for BarWindow {
    fn take_keys(&self, take: bool) {
        if take {
            (self.before_keys)();
            self.handle.request_keys();
        } else {
            give_back_keys(&self.handle);
        }
    }

    fn show(&self) {
        self.handle.show();
    }

    fn hide(&self) {
        self.handle.hide();
    }

    fn keeps_keys(&self) -> bool {
        self.keys == KeyPolicy::Exclusive
    }

    fn renew(&self) {
        self.handle.hide();
        let (own, before_keys) = (self.handle.clone(), self.before_keys.clone());
        self.handle.after_hidden(move |_, _| {
            own.show();
            before_keys();
            own.request_keys();
        });
    }

    fn resize(&self, size: (f32, f32)) {
        self.handle.resize(size);
    }
}

/// An ordinary window. An overlay without layer-shell could not change its size once it is shown.
fn page_window(page: Bar) -> WindowSpec<Bar> {
    let mut spec = AppSpec::new("Skyplane", (bar::PAGE_WIDTH, 1.0), || unreachable!("the state is given"), bar::view);
    spec.poll = Some(Bar::poll);
    spec.on_key = Some(Bar::key);
    let app = App::new(spec).with_state(page).on_close(|bar, _| {
        bar.close_page();
    });
    let options = WindowOptions::default().visible(false).borderless(true).transparent(true).min_size((0.0, 0.0));
    WindowSpec::from_app("page", app).options(options)
}

/// The desktop places it, and gives it the keys when it appears.
struct PageWindow(WindowHandle);

impl bar::Window for PageWindow {
    fn take_keys(&self, _: bool) {}

    fn show(&self) {
        self.0.open();
    }

    fn hide(&self) {
        self.0.hide();
    }

    fn keeps_keys(&self) -> bool {
        false
    }

    fn renew(&self) {}

    fn resize(&self, size: (f32, f32)) {
        self.0.resize_instant(size);
    }
}

// The ink

/// The screens and what is drawn on them.
#[derive(Clone)]
struct Stage(Arc<Mutex<Screens>>);

struct Screens {
    host: AppHandle<Option<Bars>>,
    bar: Bars,
    displays: Vec<Display>,
    /// In the order of the displays.
    inks: Vec<Screen>,
    /// Whether the desktop is shared with the model, or about to be.
    is_shared: bool,
    /// The screen the bar is on, and the name of the one the user wants it on.
    bar_on: usize,
    wanted: Option<String>,
    /// Where the last thing was drawn, or the bar is.
    current: usize,
}

struct Screen {
    /// As the system counts them, which on Windows is in pixels.
    bounds: Rect2D,
    units_per_point: f64,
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
            // Over the panels too: they can be what Skyplane points at.
            let placement = covering(Some(display), 0.0, screens.bar.has_layers());
            let units_per_point = units_per_point(display);
            let size = ((width / units_per_point) as f32, (height / units_per_point) as f32);
            let ink = ink_window(&screens.host, target(Some(display)), placement, size);
            hide_from_pictures(&ink, screens.is_shared);
            screens.inks.push(Screen { bounds: Rect2D::new(x, y, width, height), units_per_point, ink });
        }
        screens.displays = displays.to_vec();
        let names: Vec<_> = displays.iter().filter_map(|display| display.name.clone()).collect();
        screens.bar.update(move |bar, _| bar.show_screens(names.clone()));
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

    /// The model must not see what Skyplane itself shows.
    fn share(&self, is_shared: bool) {
        let mut screens = self.lock();
        if screens.is_shared != is_shared {
            screens.is_shared = is_shared;
            hide_from_pictures(&screens.bar.bar, is_shared);
            screens.inks.iter().for_each(|screen| hide_from_pictures(&screen.ink, is_shared));
        }
    }

    fn show(&self, signal: Signal) {
        let mut screens = self.lock();
        match signal {
            Signal::Point { at, label } => {
                let screen = screens.nearest(at);
                let Some(Screen { bounds, units_per_point, .. }) = screens.inks.get(screen) else { return };
                let at = [at.x - bounds.x, at.y - bounds.y].map(|distance| (distance / units_per_point) as f32);
                screens.change(screen, move |ink, now| ink.point(at, &label, now));
            }
            Signal::Clicked => screens.change(screens.current, Ink::click),
            Signal::Drawings { drawings, display, image_size: (image_width, image_height) } => {
                let bounds = display.bounds;
                let middle = Point2D::new(bounds.x + bounds.width / 2.0, bounds.y + bounds.height / 2.0);
                let screen = screens.nearest(middle);
                let units_per_point = screens.inks.get(screen).map_or(1.0, |screen| screen.units_per_point);
                let (width, height) = (bounds.width / units_per_point, bounds.height / units_per_point);
                let display = DisplayDescriptor { bounds: Rect2D::new(bounds.x, bounds.y, width, height), ..display };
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
            Signal::Draft(_) | Signal::Heard(_) | Signal::Sent(_) | Signal::Cue(_) => {}
        }
    }
}

impl Screens {
    fn place_bar(&mut self) {
        self.bar_on = bar_screen(&self.displays, self.wanted.as_deref());
        self.current = self.bar_on;
        let display = self.displays.get(self.bar_on);
        self.bar.bar.set_display(target(display));
        self.bar.bar.set_placement(Some(bar_area(display, self.bar.has_layers())));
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
        self.bar.bar.update_if(move |bar, _| {
            let ((free, place), zoom) = (bar.place(), bar.zoom());
            ink.update(move |ink, tx| {
                if has_bar && free.0 > 0.0 {
                    ink.keep_clear(free, place);
                }
                ink.enlarge(zoom);
                let now = tx.clock();
                change(ink, now);
                ink.poll(now, tx);
            });
            false
        });
    }
}

fn ink_window(
    host: &AppHandle<Option<Bars>>,
    display: DisplayTarget,
    placement: OverlayPlacement,
    size: (f32, f32),
) -> OverlayHandle<Ink> {
    let window = host.overlay(move || {
        let options =
            OverlayOptions { placement: Some(placement), display, input: OverlayInput::None, ..OverlayOptions::default() };
        let spec = OverlaySpec::new("skyplane-desktop-ink", size, ink::view)
            .options(options)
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

fn tray(app_id: &str, bar: &Bars, links: &Links) -> Result<Tray, rune::TrayError> {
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
    let spec = TraySpec::new(app_id, "Skyplane", TrayIcon::rgba(SIDE, SIDE, mark::pixels(SIDE))).tooltip("Skyplane").menu(menu);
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
                    bar.update(Bar::reveal);
                    true
                }
            },
            TrayEvent::Activate { .. } => {
                bar.update(Bar::reveal);
                true
            }
            _ => true,
        };
    })
}
