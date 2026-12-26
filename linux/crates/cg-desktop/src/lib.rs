//! Skyplane's hands and eyes on Linux desktops with Wayland, on macOS and on Windows.
//!
//! [`executor`] carries out the model's actions and [`capture`] takes the frames it decides on.
//! The engine uses them through [`session::SharedDesktop`], which has them only while the user shares
//! the desktop. [`local::LocalDesktop`] asks for that and opens the real one, with what its system offers.
//!
//! Both reach the desktop through small traits, so their rules are tested without one:
//!
//! | Trait | On Linux | On macOS | On Windows |
//! |---|---|---|---|
//! | [`windows::Windows`] | One for each kind of compositor: see [`windows`] | `WindowServer`, its list of windows | `WindowManager`, the windows of Win32 |
//! | [`input::Input`] | [`input::VirtualInput`], devices that the compositor lets programs add, or [`input::Libei`], events through the RemoteDesktop portal | `Events`, Quartz events | `Events`, through `SendInput` |
//! | [`capture::Screen`] | [`capture::PipeWire`], pictures through the ScreenCast portal | `ScreenCaptureKit` | `GraphicsCapture`, Windows Graphics Capture |
//! | [`accessibility::Inspector`] | [`accessibility::AtSpi`] | `Ax`, the Accessibility API | `Uia`, UI Automation |
//! | [`apps::Programs`] | [`apps::System`] | the same | the same |
//! | [`media::Media`] | [`media::SystemMedia`]: MPRIS, and `wpctl` for the volume | none yet | none yet |

pub mod accessibility;
pub mod apps;
pub mod capture;
pub mod downloads;
pub mod executor;
mod grant;
pub mod hotkeys;
pub mod identity;
pub mod input;
pub mod local;
pub mod media;
pub mod paused;
#[cfg(target_os = "linux")]
pub mod portal;
mod privacy;
mod scripts;
pub mod session;
pub mod sounds;
#[cfg(target_os = "linux")]
pub mod wayland;
pub mod windows;
