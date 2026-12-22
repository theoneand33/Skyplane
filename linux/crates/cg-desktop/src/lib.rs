//! Cloudglide's hands and eyes on KDE Plasma 6 with Wayland.
//!
//! [`executor`] carries out the model's actions and [`capture`] takes the frames it decides on.
//! The engine uses them through [`session::SharedDesktop`], which has them only while the user shares
//! the desktop. [`plasma::Plasma`] asks for that and opens the real one.
//!
//! Both reach the desktop through small traits, so their rules are tested without one:
//!
//! | Trait | Real one |
//! |---|---|
//! | [`windows::Windows`] | [`windows::KWin`], a KWin script that reports windows and the pointer |
//! | [`input::Input`] | [`input::Libei`], input events through the RemoteDesktop portal |
//! | [`capture::Screen`] | [`capture::PipeWire`], pictures through the ScreenCast portal |
//! | [`capture::Inspector`] | [`accessibility::AtSpi`] |
//! | [`apps::Programs`] | [`apps::System`] |

pub mod accessibility;
pub mod apps;
pub mod capture;
pub mod executor;
pub mod hotkeys;
pub mod input;
pub mod plasma;
pub mod portal;
pub mod session;
pub mod sounds;
pub mod windows;
