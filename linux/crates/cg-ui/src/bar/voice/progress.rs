//! Interpolate between reported download samples, never beyond the latest one.
use super::Bar;
use crate::look::{self, white};
use crate::setup::{Download, SetupView};
use rune::{El, Tx, el};

fn fraction(value: f32) -> f32 {
    if value.is_finite() { value.clamp(0.0, 1.0) } else { 0.0 }
}

pub(in crate::bar) fn percent(share: f32) -> String {
    format!("{}%", (fraction(share) * 100.0) as u32)
}

#[derive(Default)]
pub(in crate::bar) struct Progress {
    from: f32,
    target: f32,
    start: f64,
    displayed: f32,
}

impl Progress {
    pub(in crate::bar) fn new(setup: &SetupView) -> Self {
        let target = match setup.download {
            Download::Running(value) => fraction(value),
            _ => 0.0,
        };
        Self { from: target, target, displayed: target, ..Self::default() }
    }

    fn sample(&self, now: f64) -> f32 {
        let t = ((now - self.start) / 0.1).clamp(0.0, 1.0) as f32;
        if t >= 1.0 { self.target } else { self.from + (self.target - self.from) * t }
    }

    pub(in crate::bar) fn update(&mut self, value: f32, continues: bool, tx: &mut Tx) {
        let target = fraction(value);
        if continues && self.target == target {
            return;
        }
        let start = tx.clock();
        let from = if continues { self.sample(start) } else { target };
        *self = Self { from, target, start, displayed: from };
        if from != target {
            tx.wake_after(look::FRAME);
        }
    }

    pub(in crate::bar) fn poll(&mut self, now: f64, visible: bool, tx: &mut Tx) -> bool {
        if self.displayed == self.target {
            return false;
        }
        self.displayed = if visible { self.sample(now) } else { self.target };
        if self.displayed != self.target {
            tx.wake_after(look::FRAME);
        }
        visible
    }
}

pub(in crate::bar) fn track(bar: &Bar, width: f32, is_still: bool) -> El {
    const HEIGHT: f32 = 3.0;
    let progress = &bar.progress;
    let share = if is_still { progress.target } else { progress.displayed };
    let id = bar.setup.voice().map_or("", |v| v.id);
    let fill = (share > 0.0).then(|| {
        el().key(format!("voice-fill-{id}"))
            .size(width, HEIGHT)
            .radius(HEIGHT / 2.0)
            .fill(white(0.9))
            .origin(0.0, 0.5)
            .scale_xy(share, 1.0)
            .motion(rune::Spring::NONE)
            .transition(rune::Transition::none())
    });
    el().key("voice-progress")
        .size(width, HEIGHT)
        .radius(HEIGHT / 2.0)
        .fill(white(0.2))
        .a11y_hidden()
        .transition(rune::Transition::none())
        .children(fill)
}
