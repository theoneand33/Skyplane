mod download;
mod hearing;
mod models;
mod online;
// Its stand-in is a shell script. Skyplane offers Superwhisper on Linux only.
#[cfg(unix)]
mod superwhisper;
mod transcriber;
