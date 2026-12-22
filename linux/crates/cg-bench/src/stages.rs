//! Single stages with the real code and no desktop.

use crate::Failure;
use cg_bench::picture::Canvas;
use cg_bench::report::percentile;
use cg_bench::voice::{phrase, recognizer, recording};
use cg_core::clock::monotonic_ms;
use cg_core::coordinates::ImageMapping;
use cg_core::models::{DisplayDescriptor, Rect2D};
use cg_desktop::accessibility::AtSpi;
use cg_desktop::capture::{Inspector, Outline, Picture};
use cg_desktop::windows::Window;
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
    let Some(transcriber) = recognizer() else {
        println!("No speech: CLOUDGLIDE_MODELS_DIR does not name a folder with the voice model.");
        return Ok(());
    };
    let start = monotonic_ms();
    let device = transcriber.prepare().await?;
    println!("{:<40}{:>9.0}", format!("speech: load the model ({device})"), monotonic_ms() - start);
    for (name, samples) in [("speech: 2 s", phrase()), ("speech: 11 s", recording())] {
        let samples: std::sync::Arc<[f32]> = samples.into();
        let mut times = Vec::new();
        for _ in 0..runs.min(10) {
            let start = monotonic_ms();
            transcriber.transcribe(samples.clone(), &CancellationToken::new()).await?;
            times.push(monotonic_ms() - start);
        }
        show(name, &times);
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

/// Reads the controls of a window that is open now, again and again. Needs a session with AT-SPI.
pub async fn outline(pid: u32, title: String, runs: usize, shows: bool) -> Result<(), Failure> {
    let inspector = AtSpi::connect().await?;
    let content = Rect2D::new(0.0, 0.0, 1920.0, 1080.0);
    let display = DisplayDescriptor { id: 0, bounds: content, scale_factor: 1.0, is_primary: true };
    // As it is, so that the places are the window's own.
    let picture = ImageMapping { image_width: 1920, image_height: 1080, display: &display };
    let window = Window { id: String::new(), app_id: String::new(), title, pid: Some(pid), content: Some(content) };
    let (mut outlines, mut checks, mut seen) = (Vec::new(), Vec::new(), Outline::default());
    for _ in 0..runs {
        let start = monotonic_ms();
        seen = inspector.outline(&window, picture).await;
        outlines.push(monotonic_ms() - start);
        let start = monotonic_ms();
        inspector.password_has_focus().await;
        checks.push(monotonic_ms() - start);
    }
    println!("{:<40}{:>9}{:>9}", "stage (ms)", "median", "p90");
    show(&format!("read {} controls", seen.text.lines().count()), &outlines);
    show("ask for a password field", &checks);
    if shows {
        println!("{}\n{:#?}", seen.text, seen.controls);
    }
    Ok(())
}
