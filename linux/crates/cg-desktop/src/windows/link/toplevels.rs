use super::tasks::{Reports, Tasks};
use super::{Desktop, LinkError, Window, Windows};
use crate::wayland::{Outputs, dispatch, follow_outputs, has_state, offers};
use async_trait::async_trait;
use std::io::Error;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use wayland_client::globals::registry_queue_init;
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, delegate_noop, event_created_child};
use wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_handle_v1::{
    self as handle, ZwlrForeignToplevelHandleV1 as Handle,
};
use wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_manager_v1::{
    self as manager, ZwlrForeignToplevelManagerV1 as Manager,
};

/// Follows the windows as a task bar does. That tells neither where they are nor which process owns
/// them.
pub struct Toplevels {
    reports: Reports<Handle>,
    connection: Connection,
    seat: WlSeat,
    follower: JoinHandle<()>,
}

struct Follower {
    outputs: Outputs,
    tasks: Tasks<Handle>,
}

impl Toplevels {
    pub async fn connect() -> Result<Self, LinkError> {
        let connection = Connection::connect_to_env().map_err(Error::other)?;
        let (globals, mut queue) = registry_queue_init::<Follower>(&connection).map_err(Error::other)?;
        if !offers(&globals, Manager::interface().name) {
            return Err(LinkError::Unsupported);
        }
        let to_us = queue.handle();
        let _manager: Manager = globals.bind(&to_us, 1..=3, ()).map_err(Error::other)?;
        let seat = globals.bind(&to_us, 1..=1, ()).map_err(Error::other)?;
        let (tasks, reports) = Tasks::new();
        let mut follower = Follower { outputs: Outputs::bind(&globals, &to_us), tasks };
        // The first answer names the windows and the second one describes them.
        for _ in 0..2 {
            queue.roundtrip(&mut follower).map_err(Error::other)?;
        }
        let events = dispatch(connection.clone(), queue, follower);
        // The end of the reports tells whoever follows them.
        let follower = tokio::spawn(async move { drop(events.await) });
        Ok(Self { reports, connection, seat, follower })
    }
}

#[async_trait]
impl Windows for Toplevels {
    fn desktop(&self) -> watch::Receiver<Desktop> {
        self.reports.desktop.clone()
    }

    async fn activate(&self, window: &Window) {
        if let Some(handle) = self.reports.handle(window) {
            handle.unset_minimized();
            handle.activate(&self.seat);
            // A failure shows in the desktop reports, where the window does not come to the front.
            let _ = self.connection.flush();
        }
    }
}

impl Drop for Toplevels {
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

impl Dispatch<Manager, ()> for Follower {
    fn event(state: &mut Self, _: &Manager, event: manager::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let manager::Event::Toplevel { toplevel } = event {
            state.tasks.add(toplevel);
        }
    }

    event_created_child!(Follower, Manager, [manager::EVT_TOPLEVEL_OPCODE => (Handle, ())]);
}

impl Dispatch<Handle, ()> for Follower {
    fn event(state: &mut Self, own: &Handle, event: handle::Event, _: &(), _: &Connection, queue: &QueueHandle<Self>) {
        let Some(task) = state.tasks.find(|handle| handle == own) else { return };
        match event {
            handle::Event::Title { title } => task.title = title,
            handle::Event::AppId { app_id } => task.app_id = app_id,
            handle::Event::State { state: words } => {
                task.is_minimized = has_state(&words, handle::State::Minimized.into());
                task.is_active = has_state(&words, handle::State::Activated.into());
            }
            handle::Event::Done => {
                task.is_known = true;
                state.report(queue);
            }
            handle::Event::Closed => {
                own.destroy();
                state.tasks.remove(|handle| handle == own);
                state.report(queue);
            }
            _ => {}
        }
    }
}
