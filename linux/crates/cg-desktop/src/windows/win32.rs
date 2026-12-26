//! The windows of Windows.
#![allow(unsafe_code)]

use super::polling::Polling;
use super::{Desktop, Screen, Window, Windows};
use crate::input::send_nothing;
use async_trait::async_trait;
use cg_core::models::Rect2D;
use std::collections::HashMap;
use std::ffi::c_void;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::sync::{Mutex, PoisonError};
use tokio::sync::watch;
use windows::Win32::Foundation::{ERROR_SUCCESS, HANDLE, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO};
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::StationsAndDesktops::{CloseDesktop, DESKTOP_CONTROL_FLAGS, DESKTOP_READOBJECTS, OpenInputDesktop};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GW_OWNER, GWL_EXSTYLE, GetClassNameW, GetForegroundWindow, GetShellWindow, GetWindow,
    GetWindowLongPtrW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, MONITORINFOF_PRIMARY, SW_RESTORE,
    SetForegroundWindow, ShowWindowAsync, WINDOW_EX_STYLE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
};
use windows::core::{BOOL, PWSTR};

/// The desktop's own windows. They count only while they have the keys.
const SHELL: &[&str] = &["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd"];
/// Menus of Windows itself.
const MENU: &str = "#32768";
/// Terminals of the old kind, whichever program runs in them.
const CONSOLE: &str = "ConsoleWindowClass";
/// The frame around an application from the Store, which belongs to a program of its own.
const FRAME: &str = "ApplicationFrameWindow";

/// The windows of Windows.
pub struct WindowManager(Polling);

#[derive(Default)]
struct Reader {
    /// The application ids of processes, which take several questions to find out.
    ids: Mutex<HashMap<u32, String>>,
}

impl WindowManager {
    pub fn connect() -> std::io::Result<Self> {
        let reader = Reader::default();
        Polling::start(move || reader.read()).map(Self)
    }
}

#[async_trait]
impl Windows for WindowManager {
    fn desktop(&self) -> watch::Receiver<Desktop> {
        self.0.desktop()
    }

    async fn activate(&self, window: &Window) {
        let Ok(id) = window.id.parse() else { return };
        // The report shows whether it worked.
        let _ = tokio::task::spawn_blocking(move || bring_forward(handle(id))).await;
    }

    fn is_backdrop(&self, window: &Window) -> bool {
        handle_of(window).is_some_and(|window| SHELL.contains(&class(window).as_str()))
    }
}

/// Brings the window that is on top of the others to the front, in place of Skyplane's own.
pub fn return_focus() {
    // SAFETY: only questions.
    let (front, shell) = unsafe { (GetForegroundWindow(), GetShellWindow()) };
    if !is_own(front) {
        return;
    }
    let top = entries().into_iter().find(|entry| entry.place.is_some() && !entry.is_shell());
    bring_forward(top.map_or(shell, |entry| handle(entry.id)));
}

/// The menus and lists that `window` has open, which are windows of their own.
pub(crate) fn popups_over(window: &Window) -> Vec<HWND> {
    let above = entries().into_iter().take_while(|entry| entry.id.to_string() != window.id);
    // SAFETY: only a question. A menu does not tell which window it belongs to.
    let owner = |entry: &Entry| unsafe { GetWindow(handle(entry.id), GW_OWNER) }.ok();
    let is_part = |entry: &Entry| entry.class == MENU || owner(entry) == handle_of(window);
    above.filter(|entry| Some(entry.pid) == window.pid && is_part(entry)).map(|entry| handle(entry.id)).collect()
}

/// Whether a window is Skyplane's.
pub(crate) fn is_own(window: HWND) -> bool {
    process(window) == std::process::id()
}

/// The handle behind the id of a window.
pub(crate) fn handle_of(window: &Window) -> Option<HWND> {
    window.id.parse().ok().map(handle)
}

fn handle(id: isize) -> HWND {
    HWND(id as *mut c_void)
}

fn bring_forward(window: HWND) {
    // Windows lets only the program with the latest input do this, so Skyplane sends one that does nothing.
    send_nothing();
    // SAFETY: the window may be gone by now, which these calls answer with an error.
    unsafe {
        if IsIconic(window).as_bool() {
            let _ = ShowWindowAsync(window, SW_RESTORE);
        }
        let _ = SetForegroundWindow(window);
    }
}

impl Reader {
    fn read(&self) -> Desktop {
        if is_locked() {
            return Desktop { screens: screens(), front: Some("locked".into()), windows: vec![locked()], hides_stacking: false };
        }
        // SAFETY: only a question.
        let front = unsafe { GetForegroundWindow() };
        let front = (!front.is_invalid() && !is_own(front)).then_some(front.0 as isize);
        // The topmost comes first.
        let mut entries: Vec<_> = entries().into_iter().filter(|entry| !entry.is_shell() || Some(entry.id) == front).collect();
        if let Some(id) = front
            && !entries.iter().any(|entry| entry.id == id)
        {
            // An invisible window can have the keys, too.
            entries.push(Entry { place: None, ..Entry::new(handle(id)) });
        }
        // Minimized windows are somewhere in between, but cover nothing.
        entries.sort_by_key(|entry| entry.place.is_none());
        let window = |entry: &Entry| Window {
            id: entry.id.to_string(),
            app_id: self.app_id(entry),
            title: entry.title.clone(),
            pid: Some(entry.pid),
            content: entry.place,
            is_minimized: is_minimized(handle(entry.id)),
        };
        let windows = entries.iter().rev().map(window).collect();
        self.forget_all_but(&entries);
        Desktop { screens: screens(), windows, hides_stacking: false, front: front.map(|id| id.to_string()) }
    }

    fn app_id(&self, entry: &Entry) -> String {
        if entry.class == CONSOLE {
            return "conhost".into();
        }
        let mut ids = self.ids.lock().unwrap_or_else(PoisonError::into_inner);
        ids.entry(entry.owner).or_insert_with(|| app_id(entry.owner).unwrap_or_default()).clone()
    }

    /// The system gives the number of a process that has ended to a new one.
    fn forget_all_but(&self, entries: &[Entry]) {
        let mut ids = self.ids.lock().unwrap_or_else(PoisonError::into_inner);
        ids.retain(|pid, _| entries.iter().any(|entry| entry.owner == *pid));
    }
}

/// Whether Windows shows its own desktop, on which it asks for a password or a permission. No program sees it.
fn is_locked() -> bool {
    // SAFETY: the desktop is closed after it was opened.
    unsafe {
        match OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS) {
            Ok(desktop) => {
                let _ = CloseDesktop(desktop);
                false
            }
            Err(_) => true,
        }
    }
}

/// What stands for that desktop: the program that asks on most of them.
fn locked() -> Window {
    Window { id: "locked".into(), app_id: "LogonUI".into(), title: String::new(), pid: None, content: None, is_minimized: false }
}

/// The id by which the Start menu knows a program from a package, or else the name of its file: `notepad`.
fn app_id(pid: u32) -> Option<String> {
    // SAFETY: the handle is closed at the end, and the texts have room for as much as is said.
    unsafe {
        let process = OwnedHandle::from_raw_handle(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?.0);
        let process = HANDLE(process.as_raw_handle());
        let (mut text, mut length) = ([0_u16; 1024], 1024);
        if GetApplicationUserModelId(process, &mut length, Some(PWSTR(text.as_mut_ptr()))) == ERROR_SUCCESS {
            // The end of the text counts here.
            return String::from_utf16(&text[..(length as usize).saturating_sub(1)]).ok();
        }
        length = text.len() as u32;
        QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(text.as_mut_ptr()), &mut length).ok()?;
        let path = String::from_utf16(&text[..length as usize]).ok()?;
        Path::new(&path).file_stem()?.to_str().map(str::to_owned)
    }
}

/// A top-level window.
struct Entry {
    id: isize,
    pid: u32,
    /// The process of the application, which another one can put into a frame.
    owner: u32,
    class: String,
    title: String,
    /// `None` while it is minimized.
    place: Option<Rect2D>,
}

impl Entry {
    fn new(window: HWND) -> Self {
        let (pid, class) = (process(window), class(window));
        let owner = if class == FRAME { framed(window, pid).unwrap_or(pid) } else { pid };
        let mut title = [0; 256];
        // SAFETY: a window of another process answers from memory, so none can hold this up.
        let length = unsafe { GetWindowTextW(window, &mut title) };
        let title = String::from_utf16_lossy(&title[..length as usize]);
        Self { id: window.0 as isize, pid, owner, class, title, place: place(window) }
    }

    fn is_shell(&self) -> bool {
        SHELL.contains(&self.class.as_str())
    }
}

/// The windows that the user can see or bring back, the topmost first, without Skyplane's own.
fn entries() -> Vec<Entry> {
    let mut windows: Vec<HWND> = Vec::new();
    // SAFETY: `collect` gets the list it was written for, and only during this call.
    let _ = unsafe { EnumWindows(Some(collect), LPARAM((&raw mut windows) as isize)) };
    windows.into_iter().filter(|window| is_there(*window) && !is_own(*window)).map(Entry::new).collect()
}

unsafe extern "system" fn collect(window: HWND, windows: LPARAM) -> BOOL {
    // SAFETY: this is the list that the caller gave with this function.
    unsafe { (*(windows.0 as *mut Vec<HWND>)).push(window) };
    true.into()
}

fn is_there(window: HWND) -> bool {
    // SAFETY: only questions. A window that is gone by now is not visible.
    unsafe {
        let style = WINDOW_EX_STYLE(GetWindowLongPtrW(window, GWL_EXSTYLE) as u32);
        // Clicks go through some, such as shadows and what other programs draw over the screen.
        if !IsWindowVisible(window).as_bool()
            || style.contains(WS_EX_TRANSPARENT)
            || attribute(window, DWMWA_CLOAKED.0) != Some(0)
        {
            return false;
        }
        if IsIconic(window).as_bool() {
            // Only what the taskbar shows can be brought back.
            return !style.contains(WS_EX_TOOLWINDOW) && GetWindow(window, GW_OWNER).is_err();
        }
        place(window).is_some()
    }
}

fn is_minimized(window: HWND) -> bool {
    // SAFETY: only a question.
    unsafe { IsIconic(window) }.as_bool()
}

/// Where it is without its shadow. `None` if it is minimized or has no size.
fn place(window: HWND) -> Option<Rect2D> {
    if is_minimized(window) {
        return None;
    }
    let place: RECT = attribute(window, DWMWA_EXTENDED_FRAME_BOUNDS.0)?;
    (place.right > place.left && place.bottom > place.top).then(|| rect(place))
}

fn attribute<T: Copy + Default>(window: HWND, name: i32) -> Option<T> {
    let mut value = T::default();
    let size = size_of::<T>() as u32;
    // SAFETY: the callers ask with the type that the attribute has, whose size is given.
    let answer = unsafe {
        DwmGetWindowAttribute(
            window,
            windows::Win32::Graphics::Dwm::DWMWINDOWATTRIBUTE(name),
            (&raw mut value).cast::<c_void>(),
            size,
        )
    };
    answer.ok().map(|()| value)
}

fn process(window: HWND) -> u32 {
    let mut pid = 0;
    // SAFETY: there is room for the number. It stays 0 for a window that is gone.
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    pid
}

fn class(window: HWND) -> String {
    let mut name = [0; 64];
    // SAFETY: the buffer says how long it is.
    let length = unsafe { GetClassNameW(window, &mut name) };
    String::from_utf16_lossy(&name[..length as usize])
}

/// The process whose window is inside of a frame.
fn framed(window: HWND, frame: u32) -> Option<u32> {
    let mut inside: Vec<HWND> = Vec::new();
    // SAFETY: as in `entries`.
    let _ = unsafe { EnumChildWindows(Some(window), Some(collect), LPARAM((&raw mut inside) as isize)) };
    inside.into_iter().map(process).find(|pid| ![0, frame].contains(pid))
}

fn screens() -> Vec<Screen> {
    let screen = |(monitor, bounds)| {
        let (mut dpi, mut same) = (96, 96);
        // SAFETY: there is room for both numbers, which are always the same.
        let _ = unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut same) };
        Screen { bounds, scale: f64::from(dpi) / 96.0, name: None }
    };
    monitors().into_iter().map(screen).collect()
}

/// All screens, as the system calls them, and where they are. The main one first.
pub(crate) fn monitors() -> Vec<(HMONITOR, Rect2D)> {
    let mut monitors: Vec<HMONITOR> = Vec::new();
    // SAFETY: `monitor` gets the list it was written for, and only during this call.
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(monitor), LPARAM((&raw mut monitors) as isize)) };
    let mut screens: Vec<_> = monitors.into_iter().filter_map(|monitor| Some((monitor, bounds(monitor)?))).collect();
    screens.sort_by_key(|(_, (is_main, _))| !is_main);
    screens.into_iter().map(|(monitor, (_, bounds))| (monitor, bounds)).collect()
}

/// Whether a screen is the main one, and where it is.
pub(crate) fn bounds(monitor: HMONITOR) -> Option<(bool, Rect2D)> {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    // SAFETY: the structure says how large it is.
    unsafe { GetMonitorInfoW(monitor, &mut info) }
        .as_bool()
        .then(|| (info.dwFlags & MONITORINFOF_PRIMARY != 0, rect(info.rcMonitor)))
}

unsafe extern "system" fn monitor(monitor: HMONITOR, _: HDC, _: *mut RECT, monitors: LPARAM) -> BOOL {
    // SAFETY: this is the list that the caller gave with this function.
    unsafe { (*(monitors.0 as *mut Vec<HMONITOR>)).push(monitor) };
    true.into()
}

pub(crate) fn rect(place: RECT) -> Rect2D {
    Rect2D::new(place.left.into(), place.top.into(), (place.right - place.left).into(), (place.bottom - place.top).into())
}
