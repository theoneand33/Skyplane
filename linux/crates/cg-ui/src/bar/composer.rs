//! Typing an instruction.

use super::{Bar, PAGE_PADDING, compact, handle, pinned, shortcuts};
use crate::look::{MIC, Passage, SCREEN, primary, round, space, white};
use crate::{icons, look, mark};
use cg_core::assistant::{ActivityKind, Microphone, Order, Page};
use rune::{Color, El, Key, canvas, col, el, icon, row};
use rune_kit::{TextArea, TextAreaMetrics};

pub(super) const FIELD: &str = "draft";
const TEXT: f32 = 17.0;
const MAX_LINES: usize = 5;
const LINE: f32 = TEXT * 1.25;

/// The field grows with its text, and the bar with the field.
fn field_height(bar: &Bar) -> f32 {
    let shown = format!("{}\u{200b}", bar.fields.draft.text);
    let (_, height) = rune::text::measure(&shown, &[], look::style(TEXT, 400.0), Some(bar.page_content()));
    height.clamp(LINE, LINE * MAX_LINES as f32) + 9.0
}

/// Everything but the field and what is above it.
const REST: f32 = 98.0;
/// What the button beside the question for the screen takes.
const SHARE: f32 = 118.0;
/// What the symbol beside a text takes.
const SYMBOL: f32 = 22.0;
const MOST_TEXT: f32 = 190.0;

pub(super) fn height(bar: &Bar) -> f32 {
    REST + pinned::height(bar) + field_height(bar) + above(bar).map_or(0.0, |above| above.height(bar))
}

/// What is above the field.
enum Above<'a> {
    /// The question for the screen, or why the last answer did not help.
    Consent(Result<String, &'a str>),
    Problem(&'a str),
    Status(String),
    Reply(&'a str),
    /// The last instruction, while there is no answer to it.
    Asked(&'a str),
}

fn above(bar: &Bar) -> Option<Above<'_>> {
    if bar.needs_consent() {
        let explanation = || {
            format!(
                "Share screenshots and visible context with {} for this session. Say “share screen” to continue.",
                bar.setup.model()
            )
        };
        return Some(Above::Consent(bar.problem().map_or_else(|| Ok(explanation()), Err)));
    }
    if let Some(problem) = bar.problem() {
        return Some(Above::Problem(problem));
    }
    if bar.is_busy() {
        return Some(Above::Status(compact::status(bar)));
    }
    bar.assistant
        .activity
        .iter()
        .rev()
        .find_map(|activity| match activity.kind {
            ActivityKind::Reply => Some(Above::Reply(activity.text.as_str())),
            ActivityKind::Instruction => Some(Above::Asked(activity.text.as_str())),
            _ => None,
        })
        // From before Skyplane was started.
        .or_else(|| bar.assistant.unfinished.as_deref().map(Above::Asked))
}

impl Above<'_> {
    fn text(&self, bar: &Bar) -> Passage<'_> {
        let (key, content, color, beside) = match self {
            Self::Consent(Ok(explanation)) => ("explanation", explanation.as_str(), white(0.9), SHARE),
            Self::Consent(Err(problem)) => ("problem", *problem, look::WARNING, SHARE),
            Self::Problem(problem) => ("problem", *problem, look::WARNING, SYMBOL),
            Self::Status(status) => ("status", status.as_str(), white(0.62), SYMBOL),
            Self::Reply(reply) => ("reply", *reply, Color::WHITE, SYMBOL),
            Self::Asked(asked) => ("asked", *asked, white(0.62), SYMBOL),
        };
        Passage {
            key,
            content,
            font: match self {
                Self::Reply(_) => look::style(15.0, 400.0).lh(21.0),
                _ => look::style(13.0, 400.0),
            },
            color,
            width: bar.page_content() - beside,
            most: bar.room(MOST_TEXT, REST + pinned::height(bar) + field_height(bar) + self.gap()),
        }
    }

    /// The space between it and the field.
    fn gap(&self) -> f32 {
        match self {
            Self::Reply(_) => 16.0,
            Self::Consent(_) => 12.0,
            _ => 10.0,
        }
    }

    fn height(&self, bar: &Bar) -> f32 {
        let least = match self {
            Self::Consent(_) => 84.0,
            Self::Reply(_) => 0.0,
            _ => 48.0,
        };
        (self.text(bar).height() + self.gap()).max(least)
    }

    fn view(&self, bar: &Bar) -> El {
        let place = row().w_full().h(self.height(bar)).pb(self.gap()).items_center();
        let text = self.text(bar).view();
        let symbol = match self {
            Self::Consent(_) => return place.key("consent").child(text).child(space()).child(share()),
            Self::Problem(_) => icon(&icons::CLOSE, 14.0).color(white(0.55)),
            Self::Status(_) => icon(&icons::POINTER, 14.0).color(white(0.55)),
            Self::Reply(_) => canvas(mark::still(14.0, white(0.8))).size(14.0, 14.0).self_start().mt(4.0).a11y_hidden(),
            Self::Asked(_) => icon(&icons::CLOCK, 14.0).color(white(0.55)),
        };
        place.key("progress").gap(SYMBOL - 14.0).child(symbol).child(text)
    }
}

pub(super) fn view(bar: &Bar, area: (f32, f32)) -> El {
    let mut kit = look::kit();
    // Keep the same line height when the first keystroke replaces the hint.
    let size = if bar.fields.draft.text.is_empty() { 15.0 } else { TEXT };
    kit.metrics.text_area = Some(TextAreaMetrics { style: look::style(size, 400.0).lh(LINE), padding: 0.0 });
    kit.c.text_faint = Color::srgb(0x929292);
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
    col()
        // The text field would only let go of the keys.
        .on_key_preview(|bar: &mut Bar, event, tx| event.key == Key::Escape && bar.key(event, tx))
        .w_full()
        .h_full()
        .px(PAGE_PADDING)
        .pb(PAGE_PADDING)
        .child(handle(bar, el().key("grip").w_full().h(PAGE_PADDING), area))
        .children(above(bar).map(|above| above.view(bar)))
        .children(pinned::list(bar))
        .child(el().w_full().h(field_height(bar)).child(field))
        .child(space())
        .child(controls(bar))
}

fn share() -> El {
    primary("share", "Share & send").on_press(|bar: &mut Bar| {
        // The user is writing something else, and has not finished it.
        if bar.fields.is_unrelated {
            return bar.order(Order::ShareScreen(None));
        }
        // What is in the field now counts, not what the request was when it came.
        let text = bar.fields.draft.text.trim().to_owned();
        bar.fields.draft.replace_text("");
        bar.order(Order::ShareScreen((!text.is_empty()).then_some(text)));
    })
}

fn controls(bar: &Bar) -> El {
    let open = |page| move |bar: &mut Bar| bar.order(Order::Open(page));
    let screen = if bar.is_sharing() {
        round("screen", &icons::SCREEN, &format!("Sharing the screen with {}", bar.setup.model()), Some(SCREEN))
    } else {
        round("screen", &icons::SCREEN, "Screen", None)
    };
    let mic = match bar.assistant.microphone {
        Microphone::Off => round("mic", &icons::MIC, "Talk", None).help(shortcuts::talk_help(bar)),
        Microphone::Starting => round("mic", &icons::MIC, "Starting the microphone", Some(MIC)),
        Microphone::On => round("mic", &icons::MIC, "Microphone on. Stop", Some(MIC)),
    };
    // What was cut off can be gone on with for longer than the notice offers it.
    let unfinished = bar.assistant.unfinished.as_ref().map(|_| compact::Offer::Continue);
    let offer = bar.offer().or(unfinished).filter(|_| !bar.is_busy() && !bar.needs_consent());
    let has_text = !bar.fields.draft.text.trim().is_empty();
    let last = if has_text && !bar.needs_consent() {
        look::bright("send", &icons::ARROW_UP, "Send").on_press(Bar::submit)
    } else {
        round("collapse", &icons::CHEVRON_DOWN, "Collapse", None).on_press(|bar: &mut Bar| bar.order(Order::Close))
    };
    let tools = row()
        .gap(8.0)
        .child(round("settings", &icons::SETTINGS, "Settings", None).on_press(open(Page::Agent)))
        .child(round("memory", &icons::BRAIN, "Memory", None).on_press(open(Page::Memory)))
        .children(pinned::pin(bar));
    let inputs = row()
        .gap(8.0)
        .child(screen.on_press(open(Page::Access)))
        .child(mic.on_press(|bar: &mut Bar| bar.order(Order::ToggleVoice)));
    let stop = (bar.is_active() || bar.is_sharing())
        .then(|| primary("stop", "Stop").w(72.0).h(32.0).radius(16.0).on_press(|bar: &mut Bar| bar.order(Order::Stop)));
    // Give up space between groups before pushing a button off a narrow page.
    const GROUP_GAP: f32 = 16.0;
    let gap = || el().w(GROUP_GAP).shrink();
    row()
        .w_full()
        .items_center()
        .child(tools)
        .child(gap())
        .children(offer.map(|offer| offer.button(bar)))
        .child(space().flex_basis(GROUP_GAP))
        .children(stop)
        .child(gap())
        .child(inputs)
        .child(gap())
        .child(last)
}
