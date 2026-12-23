//! Skyplane's hearing. The microphone's sound goes through the voice detector, and only clips with
//! speech reach the [`recognizer::Recognizer`] that the user chose: a voice model on this computer,
//! which keeps the sound in memory, a service on the internet, or Superwhisper.

pub mod download;
pub mod microphone;
pub mod models;
pub mod online;
pub mod recognizer;
pub mod services;
pub mod superwhisper;
pub mod transcriber;
pub mod voice;
pub mod wav;
