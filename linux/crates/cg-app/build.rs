//! Lets the program find the speech library when it is a separate file (see cg-speech/build.rs).
//! Packages put it in `lib/skyplane-desktop` next to `bin`, the application for macOS in `Frameworks`, and Windows looks
//! beside the program by itself.

fn main() {
    #[cfg(windows)]
    describe();
    println!("cargo:rerun-if-env-changed=DEP_CG_SPEECH_RUNTIME_DIR");
    let Ok(folder) = std::env::var("DEP_CG_SPEECH_RUNTIME_DIR") else { return };
    let is_mac = std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|system| system == "macos");
    let packaged = if is_mac { "@executable_path/../Frameworks" } else { "$ORIGIN/../lib/skyplane-desktop" };
    for folder in [packaged, &folder] {
        println!("cargo:rustc-link-arg=-Wl,-rpath,{folder}");
    }
}

/// What Windows shows about the program, and how it treats it. A program that was built on another system lacks that.
#[cfg(windows)]
fn describe() {
    const ICON: &str = "../../../assets/icon.ico";
    println!("cargo:rerun-if-changed={ICON}");
    println!("cargo:rerun-if-changed=windows.manifest");
    winresource::WindowsResource::new()
        .set_icon(ICON)
        .set_manifest_file("windows.manifest")
        // The Task Manager shows this as the name.
        .set("FileDescription", "Skyplane")
        .set("ProductName", "Skyplane")
        .compile()
        .expect("the resource compiler of the Windows SDK works");
}
