use crate::windows::Screen;
use cg_core::models::{Point2D, Rect2D};
use wayland_client::globals::GlobalList;
use wayland_client::protocol::wl_output::{self, Mode, Transform, WlOutput};
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::{Dispatch, QueueHandle, WEnum};
use wayland_protocols::xdg::xdg_output::zv1::client::zxdg_output_manager_v1::ZxdgOutputManagerV1;
use wayland_protocols::xdg::xdg_output::zv1::client::zxdg_output_v1::{self, ZxdgOutputV1};

/// The screens, as the compositor describes them to every client.
#[derive(Default)]
pub struct Outputs {
    manager: Option<ZxdgOutputManagerV1>,
    list: Vec<Output>,
}

pub struct Output {
    /// Its number in the registry.
    name: u32,
    pub output: WlOutput,
    /// Global screen points.
    pub bounds: Rect2D,
    /// Pixels, before `transform`.
    pub mode: (i32, i32),
    /// How the picture is turned for a screen that hangs in another direction.
    pub transform: Transform,
}

impl Output {
    /// The global screen point of a pixel in its picture.
    pub fn point_at(&self, (x, y): (f64, f64)) -> Point2D {
        let ((width, height), bounds) = (self.pixels(), self.bounds);
        Point2D::new(bounds.x + x * bounds.width / width, bounds.y + y * bounds.height / height)
    }

    /// The size of a picture of it, in pixels.
    pub fn pixels(&self) -> (f64, f64) {
        let (width, height) = (self.mode.0.into(), self.mode.1.into());
        if matches!(self.transform, Transform::_90 | Transform::_270 | Transform::Flipped90 | Transform::Flipped270) {
            (height, width)
        } else {
            (width, height)
        }
    }

    fn is_known(&self) -> bool {
        self.bounds.width > 0.0 && self.bounds.height > 0.0 && self.mode.0 > 0
    }
}

/// What a client needs to follow the screens.
pub trait HasOutputs:
    Dispatch<WlOutput, u32> + Dispatch<ZxdgOutputV1, u32> + Dispatch<ZxdgOutputManagerV1, ()> + 'static
{
}
impl<S> HasOutputs for S where
    S: Dispatch<WlOutput, u32> + Dispatch<ZxdgOutputV1, u32> + Dispatch<ZxdgOutputManagerV1, ()> + 'static
{
}

impl Outputs {
    /// Asks for all screens that are there now.
    pub fn bind<S: HasOutputs>(globals: &GlobalList, queue: &QueueHandle<S>) -> Self {
        let mut outputs = Self { manager: globals.bind(queue, 1..=3, ()).ok(), list: Vec::new() };
        let is_output = |interface: &str| interface == "wl_output";
        let names: Vec<_> = globals.contents().with_list(|list| {
            list.iter().filter(|global| is_output(&global.interface)).map(|global| (global.name, global.version)).collect()
        });
        names.into_iter().for_each(|(name, version)| outputs.add(globals.registry(), name, version, queue));
        outputs
    }

    /// A screen has been plugged in.
    pub fn add<S: HasOutputs>(&mut self, registry: &WlRegistry, name: u32, version: u32, queue: &QueueHandle<S>) {
        let output: WlOutput = registry.bind(name, version.min(3), queue, name);
        if let Some(manager) = &self.manager {
            manager.get_xdg_output(&output, queue, name);
        }
        self.list.push(Output { name, output, bounds: Rect2D::default(), mode: (0, 0), transform: Transform::Normal });
    }

    pub fn remove(&mut self, name: u32) {
        self.list.retain(|output| output.name != name);
    }

    /// Those that have said where they are.
    pub fn iter(&self) -> impl Iterator<Item = &Output> {
        self.list.iter().filter(|output| output.is_known())
    }

    pub fn screens(&self) -> Vec<Screen> {
        self.iter()
            .map(|output| Screen { bounds: output.bounds, scale: output.pixels().0 / output.bounds.width, name: None })
            .collect()
    }

    pub fn output_event(&mut self, name: u32, event: wl_output::Event) {
        let Some(output) = self.list.iter_mut().find(|output| output.name == name) else { return };
        match event {
            wl_output::Event::Mode { flags: WEnum::Value(flags), width, height, .. } if flags.contains(Mode::Current) => {
                output.mode = (width, height);
            }
            wl_output::Event::Geometry { transform: WEnum::Value(transform), .. } => {
                output.transform = transform;
            }
            _ => {}
        }
    }

    pub fn place_event(&mut self, name: u32, event: &zxdg_output_v1::Event) {
        let Some(output) = self.list.iter_mut().find(|output| output.name == name) else { return };
        match *event {
            zxdg_output_v1::Event::LogicalPosition { x, y } => (output.bounds.x, output.bounds.y) = (x.into(), y.into()),
            zxdg_output_v1::Event::LogicalSize { width, height } => {
                (output.bounds.width, output.bounds.height) = (width.into(), height.into());
            }
            _ => {}
        }
    }
}

/// Lets a client's state with the field `outputs` follow the screens. `$changed` runs after a change.
macro_rules! follow_outputs {
    ($state:ty, $changed:expr) => {
        impl wayland_client::Dispatch<wayland_client::protocol::wl_output::WlOutput, u32> for $state {
            fn event(
                state: &mut Self,
                _: &wayland_client::protocol::wl_output::WlOutput,
                event: wayland_client::protocol::wl_output::Event,
                name: &u32,
                _: &wayland_client::Connection,
                queue: &wayland_client::QueueHandle<Self>,
            ) {
                let is_done = matches!(event, wayland_client::protocol::wl_output::Event::Done);
                state.outputs.output_event(*name, event);
                if is_done {
                    $changed(state, queue);
                }
            }
        }
        impl
            wayland_client::Dispatch<wayland_protocols::xdg::xdg_output::zv1::client::zxdg_output_v1::ZxdgOutputV1, u32>
            for $state
        {
            fn event(
                state: &mut Self,
                _: &wayland_protocols::xdg::xdg_output::zv1::client::zxdg_output_v1::ZxdgOutputV1,
                event: wayland_protocols::xdg::xdg_output::zv1::client::zxdg_output_v1::Event,
                name: &u32,
                _: &wayland_client::Connection,
                queue: &wayland_client::QueueHandle<Self>,
            ) {
                state.outputs.place_event(*name, &event);
                $changed(state, queue);
            }
        }
        wayland_client::delegate_noop!($state: ignore wayland_protocols::xdg::xdg_output::zv1::client::zxdg_output_manager_v1::ZxdgOutputManagerV1);
        impl
            wayland_client::Dispatch<
                wayland_client::protocol::wl_registry::WlRegistry,
                wayland_client::globals::GlobalListContents,
            > for $state
        {
            fn event(
                state: &mut Self,
                registry: &wayland_client::protocol::wl_registry::WlRegistry,
                event: wayland_client::protocol::wl_registry::Event,
                _: &wayland_client::globals::GlobalListContents,
                _: &wayland_client::Connection,
                queue: &wayland_client::QueueHandle<Self>,
            ) {
                use wayland_client::protocol::wl_registry::Event;
                match event {
                    Event::Global { name, interface, version } if interface == "wl_output" => {
                        state.outputs.add(registry, name, version, queue);
                    }
                    Event::GlobalRemove { name } => {
                        state.outputs.remove(name);
                        $changed(state, queue);
                    }
                    _ => {}
                }
            }
        }
    };
}
pub(crate) use follow_outputs;
