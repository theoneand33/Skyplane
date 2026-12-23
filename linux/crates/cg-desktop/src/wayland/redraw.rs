//! Makes the compositor draw every screen once.

use super::{Output, Outputs, follow_outputs, offers};
use std::io::{Error, Write};
use std::os::fd::AsFd;
use wayland_client::globals::registry_queue_init;
use wayland_client::protocol::wl_buffer::WlBuffer;
use wayland_client::protocol::wl_compositor::WlCompositor;
use wayland_client::protocol::wl_region::WlRegion;
use wayland_client::protocol::wl_shm::{self, WlShm};
use wayland_client::protocol::wl_shm_pool::WlShmPool;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, delegate_noop};
use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1 as Shell};
use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1::{self as layer, ZwlrLayerSurfaceV1 as LayerSurface};

struct Painter {
    outputs: Outputs,
}

/// Shows one clear pixel on every screen for a moment. Does nothing where that is not possible. It
/// waits for the compositor and so blocks.
pub fn redraw() -> Result<(), Error> {
    let connection = Connection::connect_to_env().map_err(Error::other)?;
    let (globals, mut queue) = registry_queue_init::<Painter>(&connection).map_err(Error::other)?;
    if !offers(&globals, Shell::interface().name) {
        return Ok(());
    }
    let to_us = queue.handle();
    let compositor: WlCompositor = globals.bind(&to_us, 1..=4, ()).map_err(Error::other)?;
    let shell: Shell = globals.bind(&to_us, 1..=4, ()).map_err(Error::other)?;
    let memory: WlShm = globals.bind(&to_us, 1..=1, ()).map_err(Error::other)?;
    let mut painter = Painter { outputs: Outputs::bind(&globals, &to_us) };
    queue.roundtrip(&mut painter).map_err(Error::other)?;

    const PIXEL: [u8; 4] = [0; 4];
    let mut file = tempfile::tempfile()?;
    file.write_all(&PIXEL)?;
    let pool = memory.create_pool(file.as_fd(), PIXEL.len() as i32, &to_us, ());
    let pixel = pool.create_buffer(0, 1, 1, PIXEL.len() as i32, wl_shm::Format::Argb8888, &to_us, ());
    // It must not take a click.
    let nowhere = compositor.create_region(&to_us, ());
    let show = |output: &Output| {
        let surface = compositor.create_surface(&to_us, ());
        let name = "skyplane-desktop-redraw".into();
        let layer = shell.get_layer_surface(&surface, Some(&output.output), Layer::Overlay, name, &to_us, ());
        layer.set_size(1, 1);
        layer.set_anchor(layer::Anchor::Top | layer::Anchor::Left);
        layer.set_exclusive_zone(-1);
        surface.set_input_region(Some(&nowhere));
        surface.commit();
        (surface, layer)
    };
    let shown: Vec<_> = painter.outputs.iter().map(show).collect();
    // The compositor first gives each one its size.
    queue.roundtrip(&mut painter).map_err(Error::other)?;
    for (surface, _) in &shown {
        surface.attach(Some(&pixel), 0, 0);
        surface.damage(0, 0, 1, 1);
        surface.commit();
    }
    queue.roundtrip(&mut painter).map_err(Error::other)?;
    // It has to be there for one drawing of the screen, at least.
    std::thread::sleep(std::time::Duration::from_millis(40));
    for (surface, layer) in shown {
        layer.destroy();
        surface.destroy();
    }
    queue.roundtrip(&mut painter).map_err(Error::other).map(drop)
}

fn ignore(_: &mut Painter, _: &QueueHandle<Painter>) {}

follow_outputs!(Painter, ignore);
delegate_noop!(Painter: Shell);
delegate_noop!(Painter: WlCompositor);
delegate_noop!(Painter: WlRegion);
delegate_noop!(Painter: WlShmPool);
delegate_noop!(Painter: ignore WlBuffer);
delegate_noop!(Painter: ignore WlShm);
delegate_noop!(Painter: ignore WlSurface);

impl Dispatch<LayerSurface, ()> for Painter {
    fn event(_: &mut Self, surface: &LayerSurface, event: layer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let layer::Event::Configure { serial, .. } = event {
            surface.ack_configure(serial);
        }
    }
}
