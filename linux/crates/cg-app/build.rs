//! Lets the program find the speech library when it is a separate file (see cg-speech/build.rs).
//! Packages put it in `lib/skyplane-desktop` next to `bin`, and the application for macOS in `Frameworks`.

fn main() {
    println!("cargo:rerun-if-env-changed=DEP_CG_SPEECH_RUNTIME_DIR");
    let Ok(folder) = std::env::var("DEP_CG_SPEECH_RUNTIME_DIR") else { return };
    let is_mac = std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|system| system == "macos");
    let packaged = if is_mac { "@executable_path/../Frameworks" } else { "$ORIGIN/../lib/skyplane-desktop" };
    for folder in [packaged, &folder] {
        println!("cargo:rustc-link-arg=-Wl,-rpath,{folder}");
    }
}
