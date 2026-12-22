#![allow(unsafe_code)]

use super::{Desktop, Screen, Window, Windows, publish};
use crate::accessibility::{AxElement, window_at};
use async_trait::async_trait;
use cg_core::models::Rect2D;
use objc2::rc::autoreleasepool;
use objc2_app_kit::{NSApplicationActivationOptions, NSRunningApplication, NSWorkspace};
use objc2_core_foundation::{CFDictionary, CFNumber, CFRetained, CFString, CFType, CGRect, ConcreteType};
use objc2_core_graphics::{
    CGDirectDisplayID, CGDisplayBounds, CGDisplayCopyDisplayMode, CGDisplayMode, CGError, CGGetActiveDisplayList,
    CGRectMakeWithDictionaryRepresentation, CGWindowListCopyWindowInfo, CGWindowListOption, kCGNullWindowID, kCGWindowAlpha,
    kCGWindowBounds, kCGWindowLayer, kCGWindowName, kCGWindowNumber, kCGWindowOwnerName, kCGWindowOwnerPID,
};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;
use tokio::sync::watch;

/// How often to look for changes, since macOS reports none.
const INTERVAL: Duration = Duration::from_millis(50);
/// Below the Dock, which is 20. Dialogs and panels are above ordinary windows, which are 0.
const WINDOW_LAYERS: std::ops::Range<i64> = 0..20;
const MENU_LAYER: i64 = 101;
/// The programs that ask the user for a password or a permission. They never become the front application,
/// yet take the keys, so their windows count as the front one.
const PROMPTS: &[&str] =
    &["com.apple.SecurityAgent", "com.apple.LocalAuthentication.UIAgent", "com.apple.UserNotificationCenter"];

/// The windows of macOS.
pub struct WindowServer(Arc<Reports>);

struct Reports {
    desktop: watch::Sender<Desktop>,
    /// The application ids of processes, which need a question to another program.
    ids: Mutex<HashMap<i32, String>>,
    /// Held from reading to publishing, so that nothing old follows something newer.
    turn: Mutex<()>,
}

impl WindowServer {
    pub fn connect() -> std::io::Result<Self> {
        let reports = Arc::new(Reports { desktop: watch::Sender::default(), ids: Mutex::default(), turn: Mutex::default() });
        reports.refresh();
        let weak = Arc::downgrade(&reports);
        std::thread::Builder::new().name("windows".into()).spawn(move || {
            while let Some(reports) = Weak::upgrade(&weak) {
                reports.refresh();
                drop(reports);
                std::thread::sleep(INTERVAL);
            }
        })?;
        Ok(Self(reports))
    }
}

#[async_trait]
impl Windows for WindowServer {
    fn desktop(&self) -> watch::Receiver<Desktop> {
        self.0.refresh();
        self.0.desktop.subscribe()
    }

    async fn activate(&self, window: &Window) {
        let (Some(pid), place) = (window.pid, window.content) else { return };
        // The application answers at its own pace. The report shows whether it did.
        let _ = tokio::task::spawn_blocking(move || {
            let app = AxElement::application(pid);
            if let Some(window) = place.and_then(|place| window_at(&app, place)) {
                window.perform("AXRaise");
                window.switch_on("AXMain");
            }
            bring_forward(pid, &app);
        })
        .await;
    }
}

/// Brings the application whose window is on top of the others to the front, in place of Cloudglide's own.
pub fn return_focus() {
    let own = std::process::id();
    let is_own = |app: &NSRunningApplication| app.processIdentifier().cast_unsigned() == own;
    if !NSWorkspace::sharedWorkspace().frontmostApplication().is_some_and(|app| is_own(&app)) {
        return;
    }
    let top = entries().into_iter().find(|entry| entry.layer == 0 && entry.pid.cast_unsigned() != own);
    if let Some(entry) = top {
        let pid = entry.pid.cast_unsigned();
        bring_forward(pid, &AxElement::application(pid));
    }
}

/// Since macOS 14 a program in the background can no longer do that by the first way alone.
fn bring_forward(pid: u32, element: &AxElement) {
    if let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid.cast_signed()) {
        app.activateWithOptions(NSApplicationActivationOptions::empty());
    }
    element.switch_on("AXFrontmost");
}

impl Reports {
    fn refresh(&self) {
        let _turn = self.turn.lock().unwrap_or_else(PoisonError::into_inner);
        // Threads that are not the system's own never free what it lends them otherwise.
        publish(&self.desktop, autoreleasepool(|_| self.read()));
    }

    fn read(&self) -> Desktop {
        let own = std::process::id().cast_signed();
        let front_app = NSWorkspace::sharedWorkspace().frontmostApplication();
        let front_pid = front_app.as_ref().map(|app| app.processIdentifier()).filter(|pid| *pid != own);
        // The topmost comes first.
        let entries: Vec<_> =
            entries().into_iter().filter(|entry| entry.pid != own).map(|entry| (self.id(&entry), entry)).collect();
        let is_prompt = |id: &str| PROMPTS.iter().any(|prompt| prompt.eq_ignore_ascii_case(id));
        let is_window =
            |id: &str, entry: &Entry| WINDOW_LAYERS.contains(&entry.layer) || entry.layer == MENU_LAYER || is_prompt(id);
        let prompt = entries.iter().find(|(id, _)| is_prompt(id));
        let of_front = |entry: &Entry| Some(entry.pid) == front_pid && WINDOW_LAYERS.contains(&entry.layer);
        let mut front =
            prompt.or_else(|| entries.iter().find(|(_, entry)| of_front(entry))).map(|(_, entry)| entry.number.to_string());
        let mut windows: Vec<Window> = entries
            .iter()
            .filter(|(id, entry)| is_window(id, entry))
            .map(|(id, entry)| Window {
                id: entry.number.to_string(),
                app_id: id.clone(),
                title: entry.title.clone(),
                pid: Some(entry.pid.cast_unsigned()),
                content: Some(entry.place),
            })
            .collect();
        windows.reverse();
        // An application can be in front without a window: the Finder is, on an empty desktop.
        if let (None, Some(pid), Some(app)) = (&front, front_pid, front_app) {
            let name = app.localizedName().map(|name| name.to_string()).unwrap_or_default();
            let window = Window {
                id: format!("app-{pid}"),
                app_id: app.bundleIdentifier().map_or(name, |id| id.to_string()),
                title: String::new(),
                pid: Some(pid.cast_unsigned()),
                content: None,
            };
            front = Some(window.id.clone());
            windows.push(window);
        }
        self.forget_all_but(&entries);
        Desktop { screens: screens(), windows, hides_stacking: false, front }
    }

    /// The identifier of its bundle, or the name of a program without one.
    fn id(&self, entry: &Entry) -> String {
        let mut ids = self.ids.lock().unwrap_or_else(PoisonError::into_inner);
        let id = ids.entry(entry.pid).or_insert_with(|| {
            let app = NSRunningApplication::runningApplicationWithProcessIdentifier(entry.pid);
            app.and_then(|app| app.bundleIdentifier()).map_or_else(|| entry.owner.clone(), |id| id.to_string())
        });
        id.clone()
    }

    /// The system gives the number of a process that has ended to a new one.
    fn forget_all_but(&self, entries: &[(String, Entry)]) {
        let mut ids = self.ids.lock().unwrap_or_else(PoisonError::into_inner);
        ids.retain(|pid, _| entries.iter().any(|(_, entry)| entry.pid == *pid));
    }
}

/// A window as the window server lists it.
struct Entry {
    number: i64,
    pid: i32,
    owner: String,
    title: String,
    layer: i64,
    place: Rect2D,
}

/// What is on the screen, the topmost first. Invisible windows are left out.
fn entries() -> Vec<Entry> {
    let wanted = CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements;
    let Some(list) = CGWindowListCopyWindowInfo(wanted, kCGNullWindowID) else { return Vec::new() };
    // SAFETY: the system documents the list and its dictionaries to have these types.
    let list = unsafe { list.cast_unchecked::<CFDictionary<CFString, CFType>>() };
    list.iter().filter_map(|info| entry(&info)).collect()
}

fn entry(info: &CFDictionary<CFString, CFType>) -> Option<Entry> {
    fn get<T: ConcreteType>(info: &CFDictionary<CFString, CFType>, key: &CFString) -> Option<CFRetained<T>> {
        info.get(key)?.downcast().ok()
    }
    let number = |key| get::<CFNumber>(info, key)?.as_i64();
    let text = |key| get::<CFString>(info, key).map(|text| text.to_string()).unwrap_or_default();
    let mut place = CGRect::ZERO;
    // SAFETY: constants of the system, and a dictionary that is only read.
    unsafe {
        let bounds = get::<CFDictionary>(info, kCGWindowBounds)?;
        CGRectMakeWithDictionaryRepresentation(Some(&bounds), &raw mut place).then_some(())?;
        let is_visible = get::<CFNumber>(info, kCGWindowAlpha).and_then(|alpha| alpha.as_f64()).is_none_or(|alpha| alpha > 0.01);
        is_visible.then_some(Entry {
            number: number(kCGWindowNumber)?,
            pid: i32::try_from(number(kCGWindowOwnerPID)?).ok()?,
            owner: text(kCGWindowOwnerName),
            title: text(kCGWindowName),
            layer: number(kCGWindowLayer)?,
            place: rect(place),
        })
    }
}

/// The main screen first.
fn screens() -> Vec<Screen> {
    const MOST: u32 = 16;
    let (mut ids, mut count) = ([CGDirectDisplayID::default(); MOST as usize], 0);
    // SAFETY: there is room for as many as are asked for.
    let done = unsafe { CGGetActiveDisplayList(MOST, ids.as_mut_ptr(), &raw mut count) };
    if done != CGError::Success {
        return Vec::new();
    }
    let screen = |id: &CGDirectDisplayID| {
        let mode = CGDisplayCopyDisplayMode(*id);
        let (points, pixels) = (CGDisplayMode::width(mode.as_deref()), CGDisplayMode::pixel_width(mode.as_deref()));
        Screen {
            bounds: rect(CGDisplayBounds(*id)),
            scale: if points == 0 { 1.0 } else { pixels as f64 / points as f64 },
            name: None,
        }
    };
    ids[..count as usize].iter().map(screen).collect()
}

pub(crate) fn rect(rect: CGRect) -> Rect2D {
    Rect2D::new(rect.origin.x, rect.origin.y, rect.size.width, rect.size.height)
}
