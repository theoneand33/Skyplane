//! Protocols of COSMIC and Hyprland that no crate on crates.io has.

macro_rules! protocol {
    ($path:expr, [$($imports:path),*]) => {
        #[allow(dead_code, non_camel_case_types, unused_unsafe, unused_variables, unused_imports)]
        #[allow(non_upper_case_globals, non_snake_case, missing_docs, clippy::all, clippy::pedantic)]
        pub mod client {
            use wayland_client;
            use wayland_client::protocol::*;
            $(use $imports::{client::*};)*

            pub mod __interfaces {
                use wayland_client::backend as wayland_backend;
                use wayland_client::protocol::__interfaces::*;
                $(use $imports::{client::__interfaces::*};)*
                wayland_scanner::generate_interfaces!($path);
            }
            use self::__interfaces::*;

            wayland_scanner::generate_client_code!($path);
        }
    };
}

/// Global shortcuts whose keys the program itself chooses.
pub mod hotkey {
    protocol!("src/wayland/protocols/vicinae-hotkey-v1.xml", []);
}

pub mod cosmic_workspace {
    protocol!("src/wayland/protocols/cosmic-workspace-unstable-v1.xml", [wayland_protocols::ext::workspace::v1]);
}

pub mod cosmic_toplevel_info {
    protocol!(
        "src/wayland/protocols/cosmic-toplevel-info-unstable-v1.xml",
        [
            wayland_protocols::ext::foreign_toplevel_list::v1,
            wayland_protocols::ext::workspace::v1,
            crate::wayland::protocols::cosmic_workspace
        ]
    );
}

pub mod cosmic_toplevel_management {
    protocol!(
        "src/wayland/protocols/cosmic-toplevel-management-unstable-v1.xml",
        [
            wayland_protocols::ext::foreign_toplevel_list::v1,
            wayland_protocols::ext::workspace::v1,
            crate::wayland::protocols::cosmic_toplevel_info,
            crate::wayland::protocols::cosmic_workspace
        ]
    );
}
