//! Single stages with the real code and no desktop.

#[cfg(target_os = "linux")]
mod outline;
#[cfg(target_os = "linux")]
mod replace;
#[cfg(target_os = "linux")]
mod x11;

#[cfg(target_os = "linux")]
pub use outline::outline;
#[cfg(target_os = "linux")]
pub use replace::{Way, replace};

use crate::Failure;
use cg_bench::picture::Canvas;
use cg_bench::report::percentile;
use cg_bench::voice::{phrase, recognizers, recording};
use cg_core::clock::monotonic_ms;
use cg_desktop::capture::Picture;
use cg_speech::transcriber::Transcriber;
use std::hint::black_box;
use tokio_util::sync::CancellationToken;

pub async fn run(runs: usize) -> Result<(), Failure> {
    println!("{:<40}{:>9}{:>9}", "stage (ms)", "median", "p90");
    for (name, width, height) in [("1080p", 1920, 1080), ("1440p", 2560, 1440), ("4K", 3840, 2160)] {
        let canvas = Canvas::screen(width, height);
        let shrink = || Picture::new(canvas.raw(), 0.0).expect("a full picture");
        let small = shrink();
        time(&format!("{name}: make the picture smaller"), runs, || drop(black_box(shrink())));
        time(&format!("{name}: encode it"), runs, || drop(black_box(small.jpeg())));
        time(&format!("{name}: fingerprint"), runs, || {
            black_box(small.hash());
        });
        println!("{:<40}{:>9} bytes", format!("{name}: size"), small.jpeg().len());
    }
    let installed = recognizers();
    if installed.is_empty() {
        println!("No speech: SKYPLANE_DESKTOP_MODELS_DIR does not name a folder with a voice model.");
    }
    for (model, transcriber) in installed {
        speech(model, &transcriber, runs).await?;
        transcriber.unload().await;
    }
    Ok(())
}

async fn speech(model: &str, transcriber: &Transcriber, runs: usize) -> Result<(), Failure> {
    let start = monotonic_ms();
    let device = transcriber.prepare().await?;
    println!("{:<40}{:>9.0}", format!("{model}: load ({device})"), monotonic_ms() - start);
    for (name, samples) in [("2 s", phrase()), ("11 s", recording())] {
        let samples: std::sync::Arc<[f32]> = samples.into();
        let mut times = Vec::new();
        for _ in 0..runs.min(10) {
            let start = monotonic_ms();
            transcriber.transcribe(samples.clone(), Vec::new(), &CancellationToken::new()).await?;
            times.push(monotonic_ms() - start);
        }
        show(&format!("{model}: {name}"), &times);
    }
    Ok(())
}

fn time(name: &str, runs: usize, work: impl Fn()) {
    let once = |_| {
        let start = monotonic_ms();
        work();
        monotonic_ms() - start
    };
    show(name, &(0..runs).map(once).collect::<Vec<_>>());
}

fn show(name: &str, times: &[f64]) {
    println!("{name:<40}{:>9.1}{:>9.1}", percentile(times, 0.5), percentile(times, 0.9));
}
