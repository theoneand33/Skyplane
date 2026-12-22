//! Lets the program find the speech library when it is a separate file (see cg-speech/build.rs).
//! Packages put it in `lib/cloudglide` next to `bin`.

fn main() {
    println!("cargo:rerun-if-env-changed=DEP_CG_SPEECH_RUNTIME_DIR");
    if let Ok(folder) = std::env::var("DEP_CG_SPEECH_RUNTIME_DIR") {
        println!("cargo:rustc-link-arg=-Wl,-rpath,$ORIGIN/../lib/cloudglide:{folder}");
    }
}
