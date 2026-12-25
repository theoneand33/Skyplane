//! The small forms of the bar.

use super::{ALLOW, Bar, DENY, Face, PAGE_PADDING, grip, shortcuts};
use crate::look::{BLACK, MIC, Passage, SCREEN, primary, quiet, reachable, round, secondary, space, strong, white};
use crate::placement::{EDGE, Rect, opens_down};
use crate::{icons, look, mark};
use cg_core::assistant::{Confirmation, Microphone, Order, Page};
use cg_core::models::ConfirmationSubject;
use rune::{El, canvas, col, el, icon, row, text};

pub(super) const CONSENT: f32 = 344.0;
pub(super) const NOTICE: f32 = 414.0;
/// The buttons at both ends of a notice, and the space around them.
const NOTICE_ENDS: f32 = 110.0;
/// What the button for the offer takes beside them.
const OFFER: f32 = 94.0;
/// How much of an instruction the hint of that button shows.
const MOST_HINT: usize = 80;
const CONFIRMATION: f32 = 524.0;
/// The highest a text gets before it scrolls.
const MOST_TEXT: f32 = 220.0;
/// The same for a problem below a question.
const MOST_PROBLEM: f32 = 60.0;

pub(super) fn view(bar: &Bar, area: (f32, f32), is_still: bool) -> El {
    match bar.face() {
        Face::Launcher if bar.is_minimal() => minimal(area),
        Face::Launcher => launcher(bar, area),
        Face::Session => session(bar, area, is_still),
        Face::Confirmation => bar.assistant.confirmation.as_ref().map_or_else(el, |request| confirmation(bar, request)),
        Face::Consent(text) => notice(bar, CONSENT, text, "Opens the text field", area, |bar| {
            bar.order(Order::Open(Page::Composer));
        }),
        Face::Notice(text) => notice(bar, NOTICE, text, "Dismiss", area, |bar| bar.order(Order::DismissNotice)),
        Face::Page(_) => el(),
    }
}

/// The body of the bar: a click does `click`, a long press opens the text field, the other button
/// opens the menu, and it can be dragged.
fn body(element: El, area: (f32, f32), click: fn(&mut Bar)) -> El {
    grip(element, area)
        .on_press(click)
        .on_long_press(|bar: &mut Bar, _, _| bar.order(Order::Open(Page::Composer)))
        .on_secondary_press(|bar: &mut Bar, _, tx| bar.toggle_menu(tx))
}

fn launcher(bar: &Bar, area: (f32, f32)) -> El {
    // The button at the other end is the one for the keyboard and for screen readers.
    let talk = talk_mark(el(), area).size(48.0, 40.0).a11y_hidden();
    let write = body(reachable(el().key("write")).radius(15.0), area, |bar| bar.order(Order::Open(Page::Composer)))
        .role("button")
        .label("Control your desktop")
        .grow(1.0)
        .h(30.0)
        .center()
        .child(text("Control your desktop").font(look::style(13.0, 500.0)).color(white(1.0)));
    let mic = round("talk", &icons::MIC, "Talk", None)
        .help(shortcuts::talk_help(bar))
        .on_press(|bar: &mut Bar| bar.order(Order::ToggleVoice));
    row().w_full().h_full().items_center().child(talk).child(write).child(el().size(48.0, 40.0).center().child(mic))
}

/// The launcher without what follows its mark. The pointer opens it, so only touch, the keyboard and
/// screen readers press it.
fn minimal(area: (f32, f32)) -> El {
    let talk = talk_mark(reachable(el()).radius(15.0), area).role("button").label("Talk").size(30.0, 30.0);
    row().w_full().h_full().items_center().justify_center().child(talk)
}

/// The mark of the resting bar. It is one element in both of its forms, so it stays while they change.
fn talk_mark(element: El, area: (f32, f32)) -> El {
    body(element.key("talk-mark"), area, |bar| bar.order(Order::ToggleVoice))
        .center()
        .child(canvas(mark::still(21.0, white(1.0))).size(21.0, 21.0))
}

fn session(bar: &Bar, area: (f32, f32), is_still: bool) -> El {
    let label = if bar.only_watches() { Some("Watching") } else { bar.is_busy().then_some("Working") };
    let middle = if let Some(label) = label {
        text(label)
            .key("working-label")
            .transition(rune::Transition::asymmetric(rune::Transition::opacity(), rune::Transition::none()))
            .transition_motion(look::entrance(0.15), rune::Spring::NONE)
            .enter_delay(if is_still { 0.0 } else { 0.1 })
            .font(look::style(12.0, 500.0))
            .color(white(0.8))
    } else {
        el().size(mark::SIZE, 44.0)
    };
    let middle = body(reachable(el().key("session")).radius(15.0), area, |bar| bar.order(Order::Open(Page::Composer)))
        .role("button")
        .label(status(bar))
        .grow(1.0)
        .h_full()
        .center()
        .child(middle);
    // The word alone does not say what for.
    let middle = if bar.only_watches() { middle.help(status(bar)) } else { middle };
    row().w_full().h_full().px(7.0).items_center().child(access(bar)).child(middle).child(stop())
}

/// What a screen reader says the bar is doing.
pub(super) fn status(bar: &Bar) -> String {
    use cg_core::models::AssistantState as State;
    match &bar.assistant.state {
        State::Idle if bar.only_watches() => format!("Watching whether {}", bar.assistant.watches.join(", and whether ")),
        State::Idle if bar.is_sharing() => "Sharing the screen".into(),
        State::Idle => "Ready".into(),
        State::AwaitingConfirmation(pending) => match pending.subject {
            ConfirmationSubject::Action { .. } => "Review action".into(),
            ConfirmationSubject::MoreSteps { .. } => "Review more steps".into(),
        },
        state => state.label(),
    }
}

/// Shows what Skyplane can hear and see. It opens the page where that can be changed.
fn access(bar: &Bar) -> El {
    let hears = bar.assistant.microphone != Microphone::Off;
    let label = match (hears, bar.is_sharing()) {
        (true, true) => format!("Microphone on, sharing the screen with {}", bar.setup.model()),
        (true, false) => "Microphone on".into(),
        (false, true) => format!("Sharing the screen with {}", bar.setup.model()),
        (false, false) => "Session settings".into(),
    };
    let (symbol, tint) = match (bar.is_sharing(), hears) {
        (true, _) => (&icons::SCREEN, Some(SCREEN)),
        (false, true) => (&icons::MIC, Some(MIC)),
        (false, false) => (&icons::SLIDERS, None),
    };
    let button = round("access", symbol, &label, tint).on_press(|bar: &mut Bar| bar.order(Order::Open(Page::Access)));
    if !(hears && bar.is_sharing()) {
        return button;
    }
    let badge = el().size(13.0, 13.0).radius(6.5).fill(look::SURFACE.alpha(1.0)).center();
    button.child(badge.pin(None, None, Some(-1.0), Some(-1.0)).child(icon(&icons::MIC, 9.0).color(MIC)))
}

pub(super) fn stop() -> El {
    round("stop", &icons::STOP, "Stop", None).on_press(|bar: &mut Bar| bar.order(Order::Stop))
}

fn notice_text<'a>(bar: &Bar, width: f32, content: &'a str) -> Passage<'a> {
    Passage {
        key: "notice-text",
        content,
        font: look::style(13.0, 500.0),
        color: white(1.0),
        width: width.min(bar.page_width()) - NOTICE_ENDS - if bar.offer().is_some() { OFFER } else { 0.0 },
        most: bar.room(MOST_TEXT, 28.0),
    }
}

pub(super) fn notice_size(bar: &Bar, width: f32, content: &str) -> (f32, f32) {
    (width, (notice_text(bar, width, content).height() + 28.0).max(76.0))
}

fn notice(bar: &Bar, width: f32, content: &str, hint: &str, area: (f32, f32), click: fn(&mut Bar)) -> El {
    let message = body(reachable(col().key("notice")).radius(8.0), area, click)
        .role("button")
        .label(format!("{}. {hint}", content.trim_end_matches('.')))
        .grow(1.0)
        .min_w(0.0)
        .justify_center()
        .child(notice_text(bar, width, content).view());
    let start = if bar.is_active() || bar.is_sharing() {
        access(bar)
    } else {
        el().size(30.0, 30.0).center().child(canvas(mark::still(20.0, white(1.0))).size(20.0, 20.0))
    };
    let end = if bar.is_active() || bar.is_sharing() {
        stop()
    } else {
        round("dismiss", &icons::CLOSE, "Dismiss", None).on_press(|bar: &mut Bar| bar.order(Order::DismissNotice))
    };
    let offer = bar.offer().map(|offer| offer.button(bar));
    row().w_full().h_full().px(14.0).gap(11.0).items_center().child(start).child(message).children(offer).child(end)
}

/// What can be done about an instruction that did not end well.
#[derive(Clone, Copy)]
pub(super) enum Offer {
    /// Goes on with what was cut off.
    Continue,
    /// Tries what failed once more, and leaves out what is done already.
    RetryRest,
    /// Tries all of it once more.
    Retry,
}

impl Offer {
    pub(super) fn button(self, bar: &Bar) -> El {
        let of_unfinished = |label: &str| {
            let instruction: String = bar.assistant.unfinished.iter().flat_map(|text| text.chars()).take(MOST_HINT).collect();
            format!("{label}: {instruction}")
        };
        match self {
            Self::Continue => secondary("continue", "Continue")
                .help(of_unfinished("Continue"))
                .on_press(|bar: &mut Bar| bar.order(Order::Continue)),
            Self::RetryRest => {
                secondary("retry", "Retry").help(of_unfinished("Retry")).on_press(|bar: &mut Bar| bar.order(Order::Continue))
            }
            Self::Retry => secondary("retry", "Retry").on_press(|bar: &mut Bar| bar.order(Order::Repeat)),
        }
    }
}

fn reason(confirmation: &Confirmation) -> &str {
    match &confirmation.request.subject {
        ConfirmationSubject::Action { action, risk_reason, .. } if action.reason.is_empty() || action.is_file_drop() => {
            risk_reason
        }
        ConfirmationSubject::Action { action, .. } => &action.reason,
        ConfirmationSubject::MoreSteps { reason, .. } => reason,
    }
}

/// The title on the bar, where there is less room than on a page.
fn short_title(confirmation: &Confirmation) -> String {
    match &confirmation.request.subject {
        ConfirmationSubject::Action { target_app, .. } => format!("Confirm in {target_app}"),
        ConfirmationSubject::MoreSteps { count, .. } => more_steps(*count),
    }
}

fn page_title(confirmation: &Confirmation) -> String {
    match &confirmation.request.subject {
        ConfirmationSubject::Action { target_app, .. } => format!("Allow action in {target_app}?"),
        ConfirmationSubject::MoreSteps { count, .. } => more_steps(*count),
    }
}

fn more_steps(count: usize) -> String {
    format!("Allow {count} more steps?")
}

/// All that a confirmation asks.
pub(super) fn question(confirmation: &Confirmation) -> String {
    let title = short_title(confirmation);
    let end = if title.ends_with('?') { "" } else { "." };
    format!("{title}{end} {}", reason(confirmation))
}

fn answers(bar: &Bar, confirmation: &Confirmation) -> El {
    let hint = if bar.assistant.microphone == Microphone::On { confirmation.question } else { "" };
    let answer = |id: &str, approved| {
        let id = id.to_owned();
        move |bar: &mut Bar| bar.order(Order::Answer { id: id.clone(), approved })
    };
    let id = &confirmation.request.id;
    let (mut cancel, mut allow) = (secondary("cancel", "Cancel"), primary("allow", "Allow"));
    // Shown only where the keys get here.
    if bar.needs_keys(&bar.assistant) {
        cancel = look::with_keys(cancel, DENY.label(), white(0.62));
        allow = look::with_keys(allow, ALLOW.label(), BLACK.alpha(0.62));
    }
    row()
        .w_full()
        .gap(10.0)
        .items_center()
        .child(quiet(hint, 12.0).truncate())
        .child(space())
        .child(cancel.on_press(answer(id, false)))
        .child(allow.on_press(answer(id, true)))
}

/// A confirmation and the space around its parts, on the bar or on a page.
struct Question {
    title: String,
    title_size: f32,
    title_width: f32,
    /// How high the row of the title is at least.
    title_row: f32,
    text_size: f32,
    width: f32,
    /// Everything besides the title, the reason and the problem.
    others: f32,
    gap: f32,
    least: f32,
}

impl Question {
    fn on_bar(bar: &Bar, confirmation: &Confirmation) -> Self {
        let width = CONFIRMATION.min(bar.page_width()) - 32.0;
        Self {
            title: short_title(confirmation),
            title_size: 13.5,
            // Beside it is the button that stops.
            title_width: width - 38.0,
            title_row: 30.0,
            text_size: 12.5,
            width,
            others: 22.0 + 2.0 * 8.0 + 30.0,
            gap: 8.0,
            least: 124.0,
        }
    }

    fn on_page(bar: &Bar, confirmation: &Confirmation) -> Self {
        let width = bar.page_content();
        Self {
            title: page_title(confirmation),
            title_size: 14.0,
            title_width: width,
            title_row: 0.0,
            text_size: 13.0,
            width,
            others: 2.0 * PAGE_PADDING + 2.0 * 13.0 + 30.0,
            gap: 13.0,
            least: 212.0,
        }
    }

    fn title_height(&self) -> f32 {
        look::height(&self.title, look::style(self.title_size, 600.0), self.title_width).max(self.title_row)
    }

    fn title(&self) -> El {
        strong(self.title.clone(), self.title_size).role("heading").wrap().w(self.title_width)
    }

    fn reason<'a>(&self, bar: &Bar, confirmation: &'a Confirmation) -> Passage<'a> {
        Passage {
            key: "reason",
            content: reason(confirmation),
            font: look::style(self.text_size, 400.0),
            color: white(0.7),
            width: self.width,
            most: bar.room(MOST_TEXT, self.others + self.title_height() + self.problem_height(bar)),
        }
    }

    /// Why the spoken answer could not be understood.
    fn problem<'a>(&self, bar: &'a Bar) -> Option<Passage<'a>> {
        bar.problem().map(|content| Passage {
            key: "problem",
            content,
            font: look::style(self.text_size, 400.0),
            color: look::WARNING,
            width: self.width,
            most: MOST_PROBLEM,
        })
    }

    /// With the space above it.
    fn problem_height(&self, bar: &Bar) -> f32 {
        self.problem(bar).map_or(0.0, |problem| self.gap + problem.height())
    }

    fn height(&self, bar: &Bar, confirmation: &Confirmation) -> f32 {
        let texts = self.title_height() + self.reason(bar, confirmation).height() + self.problem_height(bar);
        (self.others + texts).max(self.least)
    }
}

pub(super) fn confirmation_size(bar: &Bar) -> (f32, f32) {
    let height = |confirmation| Question::on_bar(bar, confirmation).height(bar, confirmation);
    (CONFIRMATION, bar.assistant.confirmation.as_ref().map_or(0.0, height))
}

pub(super) fn confirmation_page_height(bar: &Bar) -> f32 {
    let height = |confirmation| Question::on_page(bar, confirmation).height(bar, confirmation);
    bar.assistant.confirmation.as_ref().map_or(0.0, height)
}

fn confirmation(bar: &Bar, confirmation: &Confirmation) -> El {
    let question = Question::on_bar(bar, confirmation);
    col()
        .key(key(confirmation))
        .w_full()
        .h_full()
        .px(16.0)
        .py(11.0)
        .justify_between()
        .child(row().w_full().gap(8.0).items_center().child(question.title()).child(space()).child(stop()))
        .child(question.reason(bar, confirmation).view())
        .children(question.problem(bar).map(|problem| problem.view()))
        .child(answers(bar, confirmation))
}

/// Another confirmation is another element. So it starts at its top, and a press that began on the one
/// before does not answer it.
fn key(confirmation: &Confirmation) -> String {
    format!("confirmation-{}", confirmation.request.id)
}

/// The confirmation while the bar is open.
pub(super) fn confirmation_page(bar: &Bar) -> El {
    let Some(confirmation) = &bar.assistant.confirmation else { return el() };
    let question = Question::on_page(bar, confirmation);
    col()
        .key(key(confirmation))
        .w_full()
        .h_full()
        .padding(PAGE_PADDING)
        .justify_between()
        .child(
            col()
                .w_full()
                .gap(question.gap)
                .child(question.title())
                .child(question.reason(bar, confirmation).view())
                .children(question.problem(bar).map(|problem| problem.view())),
        )
        .child(answers(bar, confirmation))
}

/// Appears beside the resting bar while the pointer is over it.
pub(super) fn hide_button(place: Rect) -> El {
    const SIZE: f32 = 24.0;
    reachable(el().key("hide"))
        .role("button")
        .label("Hide to the tray")
        .help("Hide to the tray")
        .hit()
        // It touches the round end of the bar, so the pointer gets there without leaving either.
        .absolute((place.x - 14.0).max(0.0), (place.y - 14.0).max(0.0))
        .size(SIZE, SIZE)
        .radius(SIZE / 2.0)
        .fill(look::SURFACE.alpha(1.0))
        .border(1.0, white(0.2))
        .center()
        .child(icon(&icons::CLOSE, 11.0).color(white(0.9)))
        // It lies beside the bar, which would otherwise take it away again.
        .on_hover_change(|bar: &mut Bar, hovered, _| bar.hovered = hovered)
        .on_press(|bar: &mut Bar| bar.hide())
}

pub(super) const FIRST_ITEM: &str = "menu-talk";

pub(super) fn menu(bar: &Bar, place: Rect, area: (f32, f32), is_still: bool) -> El {
    const ROW: f32 = 30.0;
    const SIZE: (f32, f32) = (190.0, 5.0 * ROW + 12.0);
    let entry = |key: &'static str, symbol, label: &'static str| {
        row()
            .key(key)
            .role("menuitem")
            .label(label)
            .focusable(true)
            .w_full()
            .h(ROW)
            .px(10.0)
            .gap(10.0)
            .radius(8.0)
            .items_center()
            .focus_highlight(white(0.12))
            .child(icon(symbol, 14.0).color(white(0.8)))
            .child(text(label).font(look::style(13.0, 400.0)).color(white(1.0)))
    };
    let item = |key, symbol, label, action: fn(&mut Bar)| {
        entry(key, symbol, label).on_press(move |bar: &mut Bar| {
            bar.close_menu();
            action(bar);
        })
    };
    // The page needs the keys that the menu has, so they are not given back in between.
    let page = |key, symbol, label, page| {
        entry(key, symbol, label).on_press(move |bar: &mut Bar| {
            bar.menu = false;
            bar.order(Order::Open(page));
        })
    };
    let talk = if bar.assistant.microphone == Microphone::Off {
        item(FIRST_ITEM, &icons::MIC, "Talk", |bar| bar.order(Order::ToggleVoice))
    } else {
        item(FIRST_ITEM, &icons::MIC_OFF, "Stop listening", |bar| bar.order(Order::Stop))
    };
    let down = opens_down(bar.corner(area), area);
    let insertion =
        if is_still { rune::Transition::opacity() } else { rune::Transition::scale(0.97).combined(rune::Transition::opacity()) };
    let y = if down { place.bottom() + 6.0 } else { place.y - SIZE.1 - 6.0 };
    // The bar in a corner can be narrower than the menu.
    let x = (place.middle()[0] - SIZE.0 / 2.0).min(area.0 - SIZE.0 - EDGE).max(EDGE);
    let menu = look::card(12.0).key("menu").role("menu").label("Skyplane").hit().focus_group();
    let menu = menu
        .origin(0.5, if down { 0.0 } else { 1.0 })
        .transition(rune::Transition::asymmetric(insertion, rune::Transition::none()))
        .transition_motion(look::entrance(0.15), rune::Spring::NONE)
        .modal(true, Bar::close_menu);
    menu.absolute(x, y.max(EDGE)).size(SIZE.0, SIZE.1).child(
        col()
            .w_full()
            .h_full()
            .padding(6.0)
            .child(talk)
            .child(page("menu-type", &icons::KEYBOARD, "Type", Page::Composer))
            .child(page("menu-settings", &icons::SETTINGS, "Settings", Page::Agent))
            .child(item("menu-center", &icons::CENTER, "Move to the middle", |bar| {
                bar.move_to(crate::placement::Position::BottomCenter);
            }))
            .child(item("menu-hide", &icons::HIDE, "Hide to the tray", Bar::hide)),
    )
}
