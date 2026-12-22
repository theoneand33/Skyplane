//! Cloudglide's hearing. Audio stays in memory on this computer: the microphone's sound goes
//! through the voice detector, and only clips with speech reach the recogniser.

pub mod download;
pub mod microphone;
pub mod models;
pub mod transcriber;
pub mod voice;
pub mod wav;
