//! Pinned instructions: a click carries one out, and its star removes it.

use super::Bar;
use crate::icons;
use crate::look::{enabled, reachable, round, style, white};
use crate::setup::{MOST_PINNED, SetupOrder};
use cg_core::assistant::{ActivityKind, Order};
use cg_core::engine::CONTINUE;
use rune::{El, col, el, icon, row, text};

const IN_A_ROW: usize = 3;
const ROW: f32 = 28.0;
const GAP: f32 = 8.0;
/// The space between them and the field.
const BELOW: f32 = 14.0;

/// With the space below it.
pub(super) fn height(bar: &Bar) -> f32 {
    match bar.setup.pinned.len().div_ceil(IN_A_ROW) {
        0 => 0.0,
        rows => rows as f32 * (ROW + GAP) - GAP + BELOW,
    }
}

pub(super) fn list(bar: &Bar) -> Option<El> {
    let pinned = &bar.setup.pinned;
    let width = (bar.page_content() - GAP * (IN_A_ROW - 1) as f32) / IN_A_ROW as f32;
    let rows = pinned.chunks(IN_A_ROW).map(|some| row().w_full().gap(GAP).children(some.iter().map(|text| entry(text, width))));
    (!pinned.is_empty()).then(|| col().key("pinned").w_full().h(height(bar)).gap(GAP).children(rows))
}

fn entry(instruction: &str, width: f32) -> El {
    let (run, unpin) = (instruction.to_owned(), instruction.to_owned());
    let star = reachable(el().key(format!("unpin-{instruction}")))
        .role("button")
        .label(format!("Unpin {instruction}"))
        .help("Unpin")
        .size(ROW, ROW)
        .radius(ROW / 2.0)
        .center()
        .hover_fill(white(0.12))
        .child(icon(&icons::STAR_FILLED, 12.0).color(white(0.8)))
        .on_press(move |bar: &mut Bar| bar.set_up(SetupOrder::Unpin(unpin.clone())));
    let name = reachable(row().key(format!("run-{instruction}")))
        .role("button")
        .label(format!("Run {instruction}"))
        .help(instruction.to_owned())
        .grow(1.0)
        .min_w(0.0)
        .h(ROW)
        .pr(12.0)
        .radius(ROW / 2.0)
        .items_center()
        .child(text(instruction.replace('\n', " ")).font(style(12.0, 500.0)).color(white(1.0)).truncate())
        .on_press(move |bar: &mut Bar| bar.order(Order::Run(run.clone())));
    row().w(width).h(ROW).radius(ROW / 2.0).items_center().fill(white(0.085)).hover_fill(white(0.15)).child(star).child(name)
}

/// Pins what is in the text field, or else the last instruction. `None` if there is neither.
pub(super) fn pin(bar: &Bar) -> Option<El> {
    let draft = bar.fields.draft.text.trim();
    let last = || {
        bar.assistant.activity.iter().rfind(|activity| activity.kind == ActivityKind::Instruction && activity.text != CONTINUE)
    };
    let instruction = if draft.is_empty() { last()?.text.as_str() } else { draft }.to_owned();
    if bar.setup.pinned.contains(&instruction) {
        let button = round("pin", &icons::STAR_FILLED, "Unpin this instruction", None);
        return Some(button.on_press(move |bar: &mut Bar| bar.set_up(SetupOrder::Unpin(instruction.clone()))));
    }
    let has_room = bar.setup.pinned.len() < MOST_PINNED;
    let label = if has_room { format!("Pin: {instruction}") } else { "Unpin another instruction first".into() };
    Some(enabled(round("pin", &icons::STAR, &label, None), has_room, move |bar: &mut Bar| {
        bar.set_up(SetupOrder::Pin(instruction.clone()));
    }))
}
