use super::tasks::{Reports, Tasks};
use super::{Desktop, Window, Windows};
use crate::wayland::cursor::Reading;
use crate::wayland::protocols::cosmic_toplevel_info::client::zcosmic_toplevel_handle_v1::{
    self as details, ZcosmicToplevelHandleV1 as Details,
};
use crate::wayland::protocols::cosmic_toplevel_info::client::zcosmic_toplevel_info_v1::{
    self as info, ZcosmicToplevelInfoV1 as Info,
};
use crate::wayland::protocols::cosmic_toplevel_management::client::zcosmic_toplevel_manager_v1::ZcosmicToplevelManagerV1 as Manager;
use crate::wayland::{Outputs, dispatch, follow_outputs, has_state, offers};
use async_trait::async_trait;
use cg_core::models::Rect2D;
use std::io::Error;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use wayland_client::globals::registry_queue_init;
use wayland_client::protocol::wl_output::Transform;
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, delegate_noop, event_created_child};
use wayland_protocols::ext::foreign_toplevel_list::v1::client::ext_foreign_toplevel_handle_v1::{
    self as handle, ExtForeignToplevelHandleV1 as Handle,
};
use wayland_protocols::ext::foreign_toplevel_list::v1::client::ext_foreign_toplevel_list_v1::{
    self as list, ExtForeignToplevelListV1 as List,
};

/// Follows the windows of COSMIC as its panel does.
pub struct Cosmic {
    reports: Reports<Toplevel>,
    connection: Connection,
    manager: Manager,
    seat: WlSeat,
    follower: JoinHandle<()>,
}

/// COSMIC sends the pointer's place as in the memory of a turned screen. It also takes the width and
/// height for the turn from there, so that some places are outside of the picture.
pub const READING: Reading = |output, (a, b)| {
    use Transform::{_90, _180, _270, Flipped, Flipped90, Flipped180, Flipped270};
    let (width, height) = (f64::from(output.mode.0), f64::from(output.mode.1));
    match output.transform {
        _90 => (b, height - a),
        _180 => (width - a, height - b),
        _270 => (width - b, a),
        Flipped => (width - a, b),
        Flipped90 => (b, a),
        Flipped180 => (a, height - b),
        Flipped270 => (width - b, height - a),
        _ => (a, b),
    }
};

/// Every window has two objects: the common one names it and COSMIC's own tells the rest.
#[derive(Clone, PartialEq)]
struct Toplevel {
    handle: Handle,
    details: Details,
}

struct Follower {
    outputs: Outputs,
    info: Info,
    tasks: Tasks<Toplevel>,
}

impl Cosmic {
    /// `None` on another desktop.
    pub async fn connect() -> Result<Option<Self>, Error> {
        let connection = Connection::connect_to_env().map_err(Error::other)?;
        let (globals, mut queue) = registry_queue_init::<Follower>(&connection).map_err(Error::other)?;
        let needed = [List::interface().name, Info::interface().name, Manager::interface().name];
        if needed.iter().any(|name| !offers(&globals, name)) {
            return Ok(None);
        }
        let to_us = queue.handle();
        let (tasks, reports) = Tasks::new();
        // Before the second version there is no place of a window.
        let info = globals.bind(&to_us, 2..=3, ()).map_err(Error::other)?;
        let _list: List = globals.bind(&to_us, 1..=1, ()).map_err(Error::other)?;
        let manager = globals.bind(&to_us, 1..=4, ()).map_err(Error::other)?;
        let seat = globals.bind(&to_us, 1..=1, ()).map_err(Error::other)?;
        let mut follower = Follower { outputs: Outputs::bind(&globals, &to_us), info, tasks };
        // The first answer names the windows and the others describe them.
        for _ in 0..3 {
            queue.roundtrip(&mut follower).map_err(Error::other)?;
        }
        let events = dispatch(connection.clone(), queue, follower);
        // The end of the reports tells whoever follows them.
        let follower = tokio::spawn(async move { drop(events.await) });
        Ok(Some(Self { reports, connection, manager, seat, follower }))
    }
}

#[async_trait]
impl Windows for Cosmic {
    fn desktop(&self) -> watch::Receiver<Desktop> {
        self.reports.desktop.clone()
    }

    async fn activate(&self, window: &Window) {
        if let Some(toplevel) = self.reports.handle(window) {
            self.manager.unset_minimized(&toplevel.details);
            self.manager.activate(&toplevel.details, &self.seat);
            // A failure shows in the desktop reports, where the window does not come to the front.
            let _ = self.connection.flush();
        }
    }
}

impl Drop for Cosmic {
    fn drop(&mut self) {
        self.follower.abort();
    }
}

impl Follower {
    fn report(&mut self, _: &QueueHandle<Self>) {
        self.tasks.report(self.outputs.screens());
    }
}

follow_outputs!(Follower, Follower::report);
delegate_noop!(Follower: ignore WlSeat);
delegate_noop!(Follower: ignore Manager);

impl Dispatch<List, ()> for Follower {
    fn event(state: &mut Self, _: &List, event: list::Event, _: &(), _: &Connection, queue: &QueueHandle<Self>) {
        if let list::Event::Toplevel { toplevel: handle } = event {
            let details = state.info.get_cosmic_toplevel(&handle, queue, ());
            state.tasks.add(Toplevel { handle, details });
        }
    }

    event_created_child!(Follower, List, [list::EVT_TOPLEVEL_OPCODE => (Handle, ())]);
}

impl Dispatch<Handle, ()> for Follower {
    fn event(state: &mut Self, own: &Handle, event: handle::Event, _: &(), _: &Connection, queue: &QueueHandle<Self>) {
        let is_own = |toplevel: &Toplevel| toplevel.handle == *own;
        let Some(task) = state.tasks.find(is_own) else { return };
        match event {
            handle::Event::Title { title } => task.title = title,
            handle::Event::AppId { app_id } => task.app_id = app_id,
            handle::Event::Done => state.report(queue),
            handle::Event::Closed => {
                task.handle.details.destroy();
                own.destroy();
                state.tasks.remove(is_own);
                state.report(queue);
            }
            _ => {}
        }
    }
}

impl Dispatch<Details, ()> for Follower {
    fn event(state: &mut Self, own: &Details, event: details::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        let Some(task) = state.tasks.find(|toplevel| toplevel.details == *own) else { return };
        match event {
            details::Event::State { state: words } => {
                task.is_minimized = has_state(&words, details::State::Minimized.into());
                task.is_active = has_state(&words, details::State::Activated.into());
                task.is_known = true;
            }
            // One comes for every screen that shows a part of the window.
            details::Event::Geometry { output, x, y, width, height } => {
                if let Some(output) = state.outputs.iter().find(|known| known.output == output) {
                    let (x, y) = (output.bounds.x + f64::from(x), output.bounds.y + f64::from(y));
                    task.content = Some(Rect2D::new(x, y, width.into(), height.into()));
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<Info, ()> for Follower {
    fn event(state: &mut Self, _: &Info, event: info::Event, _: &(), _: &Connection, queue: &QueueHandle<Self>) {
        if let info::Event::Done = event {
            state.report(queue);
        }
    }

    // Only the first version of the protocol sends these.
    event_created_child!(Follower, Info, [info::EVT_TOPLEVEL_OPCODE => (Details, ())]);
}
