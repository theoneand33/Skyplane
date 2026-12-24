//! `skyplane-desktop voice`: the voice models, and trying them out.

use crate::{Failure, folders};
use cg_core::ports::VoiceEvent;
use cg_core::vad::VadEvent;
use cg_speech::download::download;
use cg_speech::microphone::Microphone;
use cg_speech::models::{CATALOG, VoiceModel};
use cg_speech::transcriber::Transcriber;
use cg_speech::wav;
use std::path::PathBuf;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

#[derive(clap::Subcommand)]
pub enum Command {
    /// List the voice models.
    Models,
    /// Download a voice model. The default one if none is named.
    Download { model: Option<String> },
    /// Print what is said in a 16 kHz WAV recording.
    Transcribe {
        #[arg(long)]
        model: Option<String>,
        recording: PathBuf,
    },
    /// Print what is said into the microphone, until Ctrl+C.
    Listen {
        #[arg(long)]
        model: Option<String>,
    },
}

pub async fn run(command: Command) -> Result<(), Failure> {
    let folder = folders::models();
    let cancel = CancellationToken::new();
    match command {
        Command::Models => {
            for model in &CATALOG {
                let state = if model.is_installed(&folder) { "installed" } else { model.size_label };
                println!("{:<28} {:<26} {:<24} {state}", model.id, model.name, model.badge);
            }
        }
        Command::Download { model } => {
            let model = find(model)?;
            let show = |share| eprint!("\r{} {:.0} %", model.name, share * 100.0);
            download(&model.source, &model.path(&folder), &cancel, show).await?;
            eprintln!("\r{} is installed.", model.name);
        }
        Command::Transcribe { model, recording } => {
            let samples = wav::read(&recording)?;
            println!("{}", Transcriber::new(folder, find(model)?).transcribe(samples.into(), Vec::new(), &cancel).await?);
        }
        Command::Listen { model } => {
            let transcriber = Transcriber::new(folder, find(model)?);
            transcriber.prepare().await?;
            let (events, mut heard) = mpsc::unbounded_channel();
            let microphone = Microphone::open(events).await?;
            eprintln!("Listening. Press Ctrl+C to stop.");
            loop {
                let event = tokio::select! {
                    event = heard.recv() => event,
                    _ = tokio::signal::ctrl_c() => break,
                };
                match event {
                    Some(VoiceEvent::Speech(VadEvent::UtteranceCompleted { samples, .. })) => {
                        let text = transcriber.transcribe(samples.into(), Vec::new(), &cancel).await?;
                        // A cough or a click has no words.
                        if !text.is_empty() {
                            println!("{text}");
                        }
                    }
                    Some(VoiceEvent::Speech(_) | VoiceEvent::Level(_)) => {}
                    Some(VoiceEvent::Lost) | None => return Err("The microphone was lost.".into()),
                }
            }
            drop(microphone);
        }
    }
    Ok(())
}

fn find(id: Option<String>) -> Result<&'static VoiceModel, String> {
    match id {
        None => Ok(&CATALOG[0]),
        Some(id) => CATALOG
            .iter()
            .find(|model| model.id == id)
            .ok_or_else(|| format!("There is no voice model called {id}. See skyplane-desktop voice models.")),
    }
}
