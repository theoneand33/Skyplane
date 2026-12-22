//! Cloudglide's hands and eyes on Linux desktops with Wayland.
//!
//! [`executor`] carries out the model's actions and [`capture`] takes the frames it decides on.
//! The engine uses them through [`session::SharedDesktop`], which has them only while the user shares
//! the desktop. [`local::LocalDesktop`] asks for that and opens the real one, with what its compositor offers.
//!
//! Both reach the desktop through small traits, so their rules are tested without one:
//!
//! | Trait | Real one |
//! |---|---|
//! | [`windows::Windows`] | One for each kind of compositor: see [`windows`] |
//! | [`input::Input`] | [`input::VirtualInput`], devices that the compositor lets programs add, or [`input::Libei`], events through the RemoteDesktop portal |
//! | [`capture::Screen`] | [`capture::PipeWire`], pictures through the ScreenCast portal |
//! | [`capture::Inspector`] | [`accessibility::AtSpi`] |
//! | [`apps::Programs`] | [`apps::System`] |

pub mod accessibility;
pub mod apps;
pub mod capture;
pub mod executor;
pub mod hotkeys;
pub mod input;
pub mod local;
pub mod portal;
pub mod session;
pub mod sounds;
pub mod wayland;
pub mod windows;
