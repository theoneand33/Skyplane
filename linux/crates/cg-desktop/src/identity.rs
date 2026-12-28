//! What the system calls Skyplane.

/// On Linux the desktop file id: portals and desktops show its name and remember consent under it. On macOS the bundle id,
/// as in the application's Info.plist: the user's permissions belong to it. On Windows the id of the shortcut that the
/// setup program puts into the Start menu, which notifications need.
#[cfg(not(target_os = "macos"))]
pub const APP_ID: &str = "io.github.theoneand33.Skyplane";
#[cfg(target_os = "macos")]
pub const APP_ID: &str = "io.github.theoneand33.skyplane-desktop";
