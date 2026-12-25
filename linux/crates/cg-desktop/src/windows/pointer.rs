#![allow(unsafe_code)]

use super::{Pointer, PointerPosition};
use cg_core::models::Point2D;
use objc2_core_foundation::{
    CFMachPort, CFRetained, CFRunLoop, CFRunLoopRunResult, kCFRunLoopCommonModes, kCFRunLoopDefaultMode,
};
use objc2_core_graphics::{
    CGEvent, CGEventMask, CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement, CGEventTapProxy, CGEventType,
};
use std::ffi::c_void;
use std::io::{Error, ErrorKind};
use std::ptr::NonNull;
use std::sync::OnceLock;
use tokio::sync::{oneshot, watch};

const MOVES: [CGEventType; 4] =
    [CGEventType::MouseMoved, CGEventType::LeftMouseDragged, CGEventType::RightMouseDragged, CGEventType::OtherMouseDragged];

/// How long the pointer's place may go unread, in seconds. The events come late, or not at all, when the computer
/// is busy.
const LOOK_INTERVAL: f64 = 0.02;

struct Watch {
    reports: watch::Sender<Option<PointerPosition>>,
    tap: OnceLock<CFRetained<CFMachPort>>,
}

impl Watch {
    /// Reports where the pointer is now. An event only says where it was when that was sent.
    fn look(&self) {
        let Some(at) = place() else { return };
        let now = Some(at.into());
        self.reports.send_if_modified(|reported| {
            let is_new = *reported != now;
            *reported = now;
            is_new
        });
    }
}

/// Follows the pointer on a thread that ends once nobody listens any more.
pub async fn follow() -> std::io::Result<Pointer> {
    let reports = watch::Sender::new(place().map(PointerPosition::from));
    let pointer = reports.subscribe();
    let (started, is_started) = oneshot::channel();
    std::thread::Builder::new().name("pointer".into()).spawn(move || run(reports, started))?;
    let refused = || Error::new(ErrorKind::PermissionDenied, "macOS does not tell where the pointer is");
    if is_started.await == Ok(true) { Ok(pointer) } else { Err(refused()) }
}

fn run(reports: watch::Sender<Option<PointerPosition>>, started: oneshot::Sender<bool>) {
    let watch = Watch { reports, tap: OnceLock::new() };
    let mask = MOVES.iter().fold(0, |mask, kind| mask | (1 << kind.0)) as CGEventMask;
    // SAFETY: `watch` stays until the run loop below has ended, and only that calls `moved`.
    let tap = unsafe {
        CGEvent::tap_create(
            CGEventTapLocation::SessionEventTap,
            CGEventTapPlacement::TailAppendEventTap,
            CGEventTapOptions::ListenOnly,
            mask,
            Some(moved),
            (&raw const watch).cast_mut().cast(),
        )
    };
    let source = tap.as_deref().and_then(|tap| CFMachPort::new_run_loop_source(None, Some(tap), 0));
    let (Some(tap), Some(source), Some(run_loop)) = (tap, source, CFRunLoop::current()) else {
        let _ = started.send(false);
        return;
    };
    // SAFETY: a constant of the system.
    run_loop.add_source(Some(&source), unsafe { kCFRunLoopCommonModes });
    let tap = watch.tap.get_or_init(|| tap);
    let _ = started.send(true);
    while !watch.reports.is_closed() {
        // SAFETY: a constant of the system.
        let end = CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, LOOK_INTERVAL, false);
        // The system has taken the tap away, so there is nothing left to wait for.
        if end == CFRunLoopRunResult::Finished {
            break;
        }
        watch.look();
    }
    tap.invalidate();
}

unsafe extern "C-unwind" fn moved(
    _: CGEventTapProxy,
    kind: CGEventType,
    event: NonNull<CGEvent>,
    watch: *mut c_void,
) -> *mut CGEvent {
    // SAFETY: this is what `run` gave with the callback.
    let watch = unsafe { &*watch.cast::<Watch>() };
    if matches!(kind, CGEventType::TapDisabledByTimeout | CGEventType::TapDisabledByUserInput) {
        // The system does that when the computer was too busy to answer in time.
        if let Some(tap) = watch.tap.get() {
            CGEvent::tap_enable(tap, true);
        }
    }
    watch.look();
    event.as_ptr()
}

/// Where the pointer is now.
fn place() -> Option<Point2D> {
    let at = CGEvent::location(Some(&*CGEvent::new(None)?));
    Some(Point2D::new(at.x, at.y))
}
