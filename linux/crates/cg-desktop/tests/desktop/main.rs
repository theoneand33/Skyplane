#[cfg(target_os = "linux")]
mod apps;
#[cfg(target_os = "macos")]
mod bundles;
#[cfg(target_os = "linux")]
mod bus;
mod capture;
#[cfg(target_os = "linux")]
mod claims;
mod downloads;
#[cfg(target_os = "linux")]
mod events;
mod executor;
mod hotkeys;
#[cfg(target_os = "linux")]
mod keymap;
#[cfg(target_os = "windows")]
mod keys;
#[cfg(target_os = "linux")]
mod kwin;
#[cfg(target_os = "linux")]
mod layout;
#[cfg(target_os = "linux")]
mod libei;
#[cfg(target_os = "linux")]
mod local;
#[cfg(target_os = "linux")]
mod loudspeaker;
#[cfg(target_os = "linux")]
mod media;
mod outline;
mod picture;
#[cfg(target_os = "linux")]
mod presses;
mod scripts;
mod session;
#[cfg(target_os = "linux")]
mod sockets;
mod sounds;
#[cfg(target_os = "linux")]
mod spare_keys;
#[cfg(target_os = "windows")]
mod start_menu;
mod support;
#[cfg(target_os = "linux")]
mod virtual_input;
