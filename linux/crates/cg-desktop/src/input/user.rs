#![allow(unsafe_code)]

use super::events::MARK;
use block2::RcBlock;
use dispatch2::{MainThreadBound, run_on_main};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{NSEvent, NSEventMask, NSEventPhase, NSEventType};
use objc2_core_graphics::{CGEvent, CGEventField};
use std::ptr::NonNull;
use std::sync::Arc;
use tokio::sync::Notify;

/// Notices when the user presses a key or a button or turns the wheel, in any application but Cloudglide's
/// own. Which key it was is not looked at.
pub struct UserInput {
    noticed: Arc<Notify>,
    monitor: Option<Arc<MainThreadBound<Retained<AnyObject>>>>,
}

impl UserInput {
    pub fn watch() -> Self {
        let noticed = Arc::new(Notify::new());
        let monitor = run_on_main({
            let noticed = noticed.clone();
            move |main| {
                let mask = NSEventMask::KeyDown
                    | NSEventMask::LeftMouseDown
                    | NSEventMask::RightMouseDown
                    | NSEventMask::OtherMouseDown
                    | NSEventMask::ScrollWheel;
                let handler = RcBlock::new(move |event: NonNull<NSEvent>| {
                    // SAFETY: the event lasts as long as this call.
                    if is_from_user(unsafe { event.as_ref() }) {
                        noticed.notify_one();
                    }
                });
                let monitor = NSEvent::addGlobalMonitorForEventsMatchingMask_handler(mask, &handler);
                monitor.map(|monitor| Arc::new(MainThreadBound::new(monitor, main)))
            }
        });
        Self { noticed, monitor }
    }

    pub fn noticed(&self) -> Arc<Notify> {
        self.noticed.clone()
    }
}

impl Drop for UserInput {
    fn drop(&mut self) {
        let Some(monitor) = self.monitor.take() else { return };
        // Not waited for, since the main thread may be waiting for this one.
        dispatch2::DispatchQueue::main().exec_async(move || {
            let main = objc2::MainThreadMarker::new().expect("this queue runs on the main thread");
            // SAFETY: it is what adding the monitor returned, and it is removed once.
            unsafe { NSEvent::removeMonitor(monitor.get(main)) };
        });
    }
}

fn is_from_user(event: &NSEvent) -> bool {
    // A trackpad goes on scrolling after the fingers have left it.
    let is_momentum = event.r#type() == NSEventType::ScrollWheel && event.momentumPhase() != NSEventPhase::None;
    let mark = |event: &CGEvent| CGEvent::integer_value_field(Some(event), CGEventField::EventSourceUserData);
    !is_momentum && event.CGEvent().is_none_or(|event| mark(&event) != MARK)
}
