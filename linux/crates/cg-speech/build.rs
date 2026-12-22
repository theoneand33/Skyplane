//! Lets programs find the speech library when it is a separate file, as the ready-made one is.
//! A build script's link arguments reach only its own crate, so the place is passed on to cg-app.

fn main() {
    println!("cargo:rerun-if-env-changed=DEP_TRANSCRIBE_CPP_RUNTIME_DIR");
    if let Ok(folder) = std::env::var("DEP_TRANSCRIBE_CPP_RUNTIME_DIR") {
        println!("cargo:rustc-link-arg=-Wl,-rpath,{folder}");
        println!("cargo:runtime_dir={folder}");
    }
}
