#![allow(unsafe_code)]

use super::positions;
use super::send_input::{MARK, named};
use crate::windows::{Pointer, PointerPosition, bounds, is_own};
use cg_core::hotkey::Wanted;
use cg_core::key_chord::{KeyChord, Modifier};
use cg_core::models::Point2D;
use std::cell::RefCell;
use std::sync::Arc;
use tokio::sync::{Notify, oneshot, watch};
use windows::Win32::Foundation::{LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VIRTUAL_KEY, VK_CAPITAL, VK_CONTROL, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_RCONTROL,
    VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetCursorPos, GetForegroundWindow, GetMessageW, HC_ACTION, KBDLLHOOKSTRUCT, MSG, MSLLHOOKSTRUCT, PM_NOREMOVE,
    PeekMessageW, PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN,
    WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_QUIT, WM_RBUTTONDOWN, WM_SYSKEYDOWN,
    WM_XBUTTONDOWN, WindowFromPoint,
};

/// These alone do nothing yet.
const MODIFIERS: &[VIRTUAL_KEY] = &[
    VK_SHIFT,
    VK_LSHIFT,
    VK_RSHIFT,
    VK_CONTROL,
    VK_LCONTROL,
    VK_RCONTROL,
    VK_MENU,
    VK_LMENU,
    VK_RMENU,
    VK_LWIN,
    VK_RWIN,
    VK_CAPITAL,
];

/// Follows the pointer, and notices when the user presses a key or a button or turns the wheel, in any
/// program but Skyplane's own. The keys are compared with Skyplane's shortcuts and then forgotten.
pub struct UserInput {
    pointer: Pointer,
    noticed: Arc<Notify>,
    thread: u32,
}

struct Watch {
    pointer: watch::Sender<Option<PointerPosition>>,
    noticed: Arc<Notify>,
    /// Skyplane's own shortcuts, which the user presses to talk to it.
    shortcuts: watch::Receiver<Wanted>,
}

thread_local! {
    /// The system calls the functions below on the thread that asked for it, and gives them nothing of ours.
    static WATCH: RefCell<Option<Watch>> = const { RefCell::new(None) };
}

impl UserInput {
    pub async fn watch(shortcuts: watch::Receiver<Wanted>) -> std::io::Result<Self> {
        let noticed = Arc::new(Notify::new());
        let reports = watch::Sender::new(place().map(PointerPosition::from));
        let pointer = reports.subscribe();
        let (started, is_started) = oneshot::channel();
        let watch = Watch { pointer: reports, noticed: noticed.clone(), shortcuts };
        std::thread::Builder::new().name("input".into()).spawn(move || run(watch, started))?;
        let thread = is_started.await.map_err(std::io::Error::other)??;
        Ok(Self { pointer, noticed, thread })
    }

    pub fn noticed(&self) -> Arc<Notify> {
        self.noticed.clone()
    }

    pub fn pointer(&self) -> Pointer {
        self.pointer.clone()
    }
}

impl Drop for UserInput {
    fn drop(&mut self) {
        // SAFETY: the thread runs until it gets this message.
        let _ = unsafe { PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
    }
}

fn run(watch: Watch, started: oneshot::Sender<std::io::Result<u32>>) {
    WATCH.set(Some(watch));
    let mut message = MSG::default();
    // SAFETY: both functions have the form that the system expects, and are removed at the end. They are
    // called only while this thread waits for messages.
    unsafe {
        let hooks = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), None, 0).and_then(|mouse| {
            let keyboard = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), None, 0);
            keyboard.map(|keyboard| [mouse, keyboard]).inspect_err(|_| drop(UnhookWindowsHookEx(mouse)))
        });
        // With this the thread has a queue, so that no message to it is lost.
        let _ = PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE);
        let is_wanted = started
            .send(hooks.as_ref().map(|_| GetCurrentThreadId()).map_err(|error| std::io::Error::other(error.clone())))
            .is_ok();
        let Ok(hooks) = hooks else { return };
        while is_wanted && GetMessageW(&mut message, None, 0, 0).0 > 0 {}
        for hook in hooks {
            let _ = UnhookWindowsHookEx(hook);
        }
    }
}

unsafe extern "system" fn mouse(code: i32, kind: WPARAM, event: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: the system documents this type, and it lasts as long as the call.
        let event = unsafe { &*(event.0 as *const MSLLHOOKSTRUCT) };
        with_watch(|watch| match kind.0 as u32 {
            WM_MOUSEMOVE => {
                watch.pointer.send_replace(Some(on_screen(event.pt).into()));
            }
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN | WM_MOUSEWHEEL | WM_MOUSEHWHEEL
                // SAFETY: only a question.
                if event.dwExtraInfo != MARK && !is_own(unsafe { WindowFromPoint(event.pt) }) =>
            {
                watch.noticed.notify_one();
            }
            _ => {}
        });
    }
    // SAFETY: the arguments are passed on as they came.
    unsafe { CallNextHookEx(None, code, kind, event) }
}

unsafe extern "system" fn keyboard(code: i32, kind: WPARAM, event: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && matches!(kind.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN) {
        // SAFETY: as above.
        let event = unsafe { &*(event.0 as *const KBDLLHOOKSTRUCT) };
        let key = VIRTUAL_KEY(event.vkCode as u16);
        with_watch(|watch| {
            // SAFETY: only a question.
            let is_ours = || {
                let shortcuts = watch.shortcuts.borrow();
                let mut chords = shortcuts.iter().filter_map(|(_, keys)| KeyChord::parse(keys, &[]));
                is_own(unsafe { GetForegroundWindow() }) || chords.any(|chord| is_pressed(&chord, key, event.scanCode))
            };
            if event.dwExtraInfo != MARK && !MODIFIERS.contains(&key) && !is_ours() {
                watch.noticed.notify_one();
            }
        });
    }
    // SAFETY: the arguments are passed on as they came.
    unsafe { CallNextHookEx(None, code, kind, event) }
}

fn with_watch(notice: impl FnOnce(&Watch)) {
    WATCH.with_borrow(|watch| watch.as_ref().map(notice));
}

/// Whether `key`, which is at `place` on the keyboard, completes the chord with the modifiers that are held now.
fn is_pressed(chord: &KeyChord, key: VIRTUAL_KEY, place: u32) -> bool {
    // SAFETY: only a question.
    let is_held = |key: VIRTUAL_KEY| unsafe { GetAsyncKeyState(key.0.into()) } < 0;
    let held = [
        (Modifier::Ctrl, is_held(VK_CONTROL)),
        (Modifier::Shift, is_held(VK_SHIFT)),
        (Modifier::Alt, is_held(VK_MENU)),
        (Modifier::Meta, is_held(VK_LWIN) || is_held(VK_RWIN)),
    ];
    // Shortcuts follow the place of a letter, whatever the layout types there. Windows and Linux number the
    // places of what types a character alike.
    let is_key = named(&chord.key).map_or_else(|| positions::code(&chord.key) == Some(place), |named| named == key);
    is_key && held.iter().all(|(modifier, is_held)| chord.modifiers.contains(modifier) == *is_held)
}

fn place() -> Option<Point2D> {
    let mut at = POINT::default();
    // SAFETY: there is room for the place.
    unsafe { GetCursorPos(&mut at) }.ok().map(|()| on_screen(at))
}

/// The system tells of a move beyond the edge of the screen before it stops the pointer there.
fn on_screen(at: POINT) -> Point2D {
    let (x, y) = (f64::from(at.x), f64::from(at.y));
    // SAFETY: only a question.
    let nearest = unsafe { MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST) };
    match bounds(nearest) {
        Some((_, screen)) => Point2D::new(x.clamp(screen.x, screen.max_x() - 1.0), y.clamp(screen.y, screen.max_y() - 1.0)),
        None => Point2D::new(x, y),
    }
}
