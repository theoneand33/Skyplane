//! Typing an instruction.

use super::{Bar, compact, handle, voice};
use crate::look::{MIC, SCREEN, primary, quiet, round, space, white};
use crate::{icons, look};
use cg_core::assistant::{ActivityKind, Microphone, Order, Page};
use rune::{El, col, el, icon, row, text};
use rune_kit::{TextArea, TextAreaMetrics};

pub(super) const FIELD: &str = "draft";
const TEXT: f32 = 17.0;
const WIDTH: f32 = 504.0;
const MAX_LINES: usize = 5;
const LINE: f32 = TEXT * 1.25;

/// The field grows with its text, and the bar with the field.
fn field_height(bar: &Bar) -> f32 {
    let shown = format!("{}\u{200b}", bar.fields.draft.text);
    let (_, height) = rune::text::measure(&shown, &[], look::style(TEXT, 400.0), Some(WIDTH));
    height.clamp(LINE, LINE * MAX_LINES as f32) + 9.0
}

pub(super) fn height(bar: &Bar) -> f32 {
    let base = if bar.needs_consent() {
        212.0
    } else if bar.assistant.activity.is_empty() {
        128.0
    } else {
        176.0
    };
    base + field_height(bar) - (LINE + 9.0)
}

pub(super) fn view(bar: &Bar, area: (f32, f32)) -> El {
    let mut kit = look::kit();
    kit.metrics.text_area = Some(TextAreaMetrics { style: look::style(TEXT, 400.0), padding: 0.0 });
    let field = TextArea::new(&bar.fields.draft)
        .plain()
        .width(None)
        .label("Instruction")
        .placeholder("What would you like to do?")
        .auto_grow(1, MAX_LINES)
        .on_edit(|bar: &mut Bar| &mut bar.fields.draft)
        .on_submit(|bar: &mut Bar, _| bar.submit())
        .build(&kit)
        .key(FIELD);
    let above = if bar.needs_consent() {
        Some(consent(bar))
    } else if bar.assistant.activity.is_empty() {
        None
    } else {
        Some(progress(bar))
    };
    col()
        .w_full()
        .h_full()
        .px(20.0)
        .pb(20.0)
        .child(handle(bar, el().key("grip").w_full().h(20.0), area))
        .children(above)
        .child(el().w_full().h(field_height(bar)).child(field))
        .child(space())
        .child(controls(bar))
}

/// What the assistant is doing, or what it was last asked.
fn progress(bar: &Bar) -> El {
    let is_asked = |activity: &&cg_core::assistant::Activity| activity.kind == ActivityKind::Instruction;
    let last = || bar.assistant.activity.iter().rev().find(is_asked).map(|activity| activity.text.clone());
    let (symbol, content) = match bar.problem() {
        Some(problem) => (&icons::CLOSE, voice::problem(problem)),
        None if bar.is_busy() => (&icons::POINTER, quiet(compact::status(bar), 13.0).wrap().max_lines(2)),
        None => (&icons::CLOCK, quiet(last().unwrap_or_default(), 13.0).wrap().max_lines(2)),
    };
    row()
        .key("progress")
        .w_full()
        .h(48.0)
        .pb(10.0)
        .gap(8.0)
        .items_center()
        .child(icon(symbol, 14.0).color(white(0.55)))
        .child(content.grow(1.0).min_w(0.0))
}

fn consent(bar: &Bar) -> El {
    let explanation = format!(
        "Share screenshots and visible context with {} for this session. Say “share screen” to continue.",
        bar.setup.model()
    );
    let explanation = match bar.problem() {
        Some(problem) => voice::problem(problem),
        None => text(explanation).font(look::style(13.0, 400.0)).color(white(0.9)).wrap(),
    };
    row().key("consent").w_full().h(84.0).pb(12.0).gap(14.0).items_center().child(explanation.grow(1.0).min_w(0.0)).child(
        primary("share", "Share & send").on_press(|bar: &mut Bar| {
            // What is in the field now counts, not what the request was when it came.
            let text = bar.fields.draft.text.trim().to_owned();
            bar.fields.draft.replace_text("");
            bar.order(Order::ShareScreen((!text.is_empty()).then_some(text)));
        }),
    )
}

fn controls(bar: &Bar) -> El {
    let open = |page| move |bar: &mut Bar| bar.order(Order::Open(page));
    let screen = if bar.is_sharing() {
        round("screen", &icons::SCREEN, &format!("Sharing the screen with {}", bar.setup.model()), Some(SCREEN))
    } else {
        round("screen", &icons::SCREEN, "Screen", None)
    };
    let mic = match bar.assistant.microphone {
        Microphone::Off => round("mic", &icons::MIC, "Talk", None),
        Microphone::Starting => round("mic", &icons::MIC, "Starting the microphone", Some(MIC)),
        Microphone::On => round("mic", &icons::MIC_OFF, "Microphone on. Stop", Some(MIC)),
    };
    let has_text = !bar.fields.draft.text.trim().is_empty();
    let last = if has_text && !bar.needs_consent() {
        look::bright("send", &icons::ARROW_UP, "Send").on_press(Bar::submit)
    } else {
        round("collapse", &icons::CHEVRON_DOWN, "Collapse", None).on_press(|bar: &mut Bar| bar.order(Order::Close))
    };
    row()
        .w_full()
        .gap(10.0)
        .items_center()
        .child(round("settings", &icons::SETTINGS, "Settings", None).on_press(open(Page::Agent)))
        .child(space())
        .children((bar.is_active() || bar.is_sharing()).then(compact::stop))
        .child(screen.on_press(open(Page::Access)))
        .child(round("memory", &icons::BRAIN, "Memory", None).on_press(open(Page::Memory)))
        .child(mic.on_press(|bar: &mut Bar| bar.order(Order::ToggleVoice)))
        .child(last)
}
