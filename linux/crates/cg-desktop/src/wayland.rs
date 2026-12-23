//! What Skyplane does as a Wayland client, for compositors that offer it to any program: their
//! windows, the pointer's place, and input. Each part has a connection of its own.

pub mod cursor;
mod outputs;
pub(crate) mod protocols;
pub mod redraw;

pub(crate) use outputs::follow_outputs;
pub use outputs::{Output, Outputs};

use rustix::net::{RecvFlags, recv};
use std::convert::Infallible;
use std::io::{Error, ErrorKind};
use std::os::fd::AsFd;
use tokio::io::Interest;
use tokio::net::UnixStream;
use wayland_client::backend::WaylandError;
use wayland_client::globals::GlobalList;
use wayland_client::{Connection, EventQueue};

/// Connects to the compositor of this session.
pub fn connect() -> Result<Connection, Error> {
    Connection::connect_to_env().map_err(Error::other)
}

/// Whether the compositor offers this interface.
pub fn offers(globals: &GlobalList, interface: &str) -> bool {
    globals.contents().with_list(|list| list.iter().any(|global| global.interface == interface))
}

/// Whether a window's list of states has `wanted`. The protocols send them as an array of numbers.
pub(crate) fn has_state(states: &[u8], wanted: u32) -> bool {
    states.as_chunks().0.iter().any(|state| u32::from_ne_bytes(*state) == wanted)
}

/// Hands events to `state` until the compositor is gone.
pub async fn dispatch<S>(connection: Connection, mut queue: EventQueue<S>, mut state: S) -> Result<Infallible, Error> {
    let socket = std::os::unix::net::UnixStream::from(connection.as_fd().try_clone_to_owned()?);
    // The Wayland library waits for nothing by itself, so this changes nothing for it.
    socket.set_nonblocking(true)?;
    let socket = UnixStream::from_std(socket)?;
    loop {
        queue.dispatch_pending(&mut state).map_err(Error::other)?;
        match connection.flush() {
            Err(WaylandError::Io(error)) if error.kind() != ErrorKind::WouldBlock => return Err(error),
            Err(error @ WaylandError::Protocol(_)) => return Err(Error::other(error)),
            // What does not fit now goes with the next event.
            _ => {}
        }
        // Without a guard there are events to hand out already.
        let Some(events) = queue.prepare_read() else { continue };
        socket.readable().await?;
        let read = socket.try_io(Interest::READABLE, || {
            // The library does not tell when there was nothing left to read. Without that answer tokio takes
            // the socket for readable for ever, and this loop never rests.
            recv(&socket, &mut [0; 1], RecvFlags::PEEK)?;
            match events.read() {
                Ok(_) => Ok(()),
                Err(WaylandError::Io(error)) => Err(error),
                Err(error) => Err(Error::other(error)),
            }
        });
        if let Err(error) = read
            && error.kind() != ErrorKind::WouldBlock
        {
            return Err(error);
        }
    }
}
