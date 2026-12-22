//! The parts of the benchmark: a desktop, a voice and a model that behave the same every time, so
//! that what changes between two versions is Cloudglide's own time.
//!
//! Everything goes through the interfaces the real program uses. See `linux/docs/performance.md`.

pub mod delays;
pub mod desk;
pub mod picture;
pub mod report;
pub mod run;
pub mod scene;
pub mod script;
pub mod voice;
