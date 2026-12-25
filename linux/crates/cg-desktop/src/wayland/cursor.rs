//! Reports the pointer's place through the protocol for capturing the screen, which describes the
//! pointer apart from the picture. No picture is taken here.

use super::{Output, Outputs, dispatch, follow_outputs, offers};
use crate::windows::{Pointer, PointerPosition};
use std::io::Error;
use tokio::sync::watch;
use wayland_client::globals::registry_queue_init;
use wayland_client::protocol::wl_pointer::WlPointer;
use wayland_client::protocol::wl_seat::{self, Capability, WlSeat};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, WEnum, delegate_noop};
use wayland_protocols::ext::image_capture_source::v1::client::ext_image_capture_source_v1::ExtImageCaptureSourceV1;
use wayland_protocols::ext::image_capture_source::v1::client::ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1 as Sources;
use wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_cursor_session_v1::{
    self as session, ExtImageCopyCaptureCursorSessionV1 as Session,
};
use wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1 as Captures;

struct Follower {
    outputs: Outputs,
    sources: Sources,
    captures: Captures,
    device: Option<WlPointer>,
    /// One for each screen, by the screen's id.
    sessions: Vec<(wayland_client::backend::ObjectId, Session)>,
    pointer: watch::Sender<Option<PointerPosition>>,
    reading: Reading,
}

/// Which pixel of a screen's picture the compositor means by a position. The protocol leaves room for
/// more than one reading.
pub type Reading = fn(&Output, (f64, f64)) -> (f64, f64);

/// The picture as the user sees it.
pub const UPRIGHT: Reading = |_, at| at;

/// Follows the pointer as long as somebody uses the result. `None` if the compositor lacks the
/// protocol.
pub fn follow(reading: Reading) -> Result<Option<Pointer>, Error> {
    let connection = Connection::connect_to_env().map_err(Error::other)?;
    let (globals, mut queue) = registry_queue_init::<Follower>(&connection).map_err(Error::other)?;
    if [Sources::interface().name, Captures::interface().name].iter().any(|name| !offers(&globals, name)) {
        return Ok(None);
    }
    let to_us = queue.handle();
    let _seat: WlSeat = globals.bind(&to_us, 1..=1, ()).map_err(Error::other)?;
    let (sender, pointer) = watch::channel(None);
    let mut follower = Follower {
        outputs: Outputs::bind(&globals, &to_us),
        sources: globals.bind(&to_us, 1..=1, ()).map_err(Error::other)?,
        captures: globals.bind(&to_us, 1..=1, ()).map_err(Error::other)?,
        device: None,
        sessions: Vec::new(),
        pointer: sender.clone(),
        reading,
    };
    // Errors in what the compositor grants show here and not later.
    for _ in 0..3 {
        queue.roundtrip(&mut follower).map_err(Error::other)?;
    }
    let events = dispatch(connection, queue, follower);
    tokio::spawn(async move {
        tokio::select! {
            _ = events => {}
            () = sender.closed() => {}
        }
    });
    Ok(Some(pointer))
}

impl Follower {
    /// Follows the pointer on every screen that is there now, and only on those.
    fn watch(&mut self, queue: &QueueHandle<Self>) {
        let Some(device) = &self.device else { return };
        let ids: Vec<_> = self.outputs.iter().map(|output| output.output.id()).collect();
        self.sessions.retain(|(id, session)| {
            let is_there = ids.contains(id);
            if !is_there {
                session.destroy();
            }
            is_there
        });
        for output in self.outputs.iter() {
            let id = output.output.id();
            if self.sessions.iter().all(|(known, _)| *known != id) {
                let source = self.sources.create_source(&output.output, queue, ());
                self.sessions.push((id.clone(), self.captures.create_pointer_cursor_session(&source, device, queue, id)));
                source.destroy();
            }
        }
    }
}

follow_outputs!(Follower, Follower::watch);
delegate_noop!(Follower: ignore WlPointer);
delegate_noop!(Follower: Sources);
delegate_noop!(Follower: Captures);
delegate_noop!(Follower: ExtImageCaptureSourceV1);

impl Dispatch<WlSeat, ()> for Follower {
    fn event(state: &mut Self, seat: &WlSeat, event: wl_seat::Event, _: &(), _: &Connection, queue: &QueueHandle<Self>) {
        let wl_seat::Event::Capabilities { capabilities: WEnum::Value(has) } = event else { return };
        // Without a mouse there is one only while Skyplane adds its own.
        match (has.contains(Capability::Pointer), &state.device) {
            (true, None) => {
                state.device = Some(seat.get_pointer(queue, ()));
                state.watch(queue);
            }
            (false, Some(_)) => {
                state.device = None;
                state.sessions.drain(..).for_each(|(_, session)| session.destroy());
            }
            _ => {}
        }
    }
}

impl Dispatch<Session, wayland_client::backend::ObjectId> for Follower {
    fn event(
        state: &mut Self,
        _: &Session,
        event: session::Event,
        id: &wayland_client::backend::ObjectId,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let session::Event::Position { x, y } = event
            && let Some(output) = state.outputs.iter().find(|output| output.output.id() == *id)
        {
            let at = output.point_at((state.reading)(output, (x.into(), y.into())));
            state.pointer.send_replace(Some(at.into()));
        }
    }
}
