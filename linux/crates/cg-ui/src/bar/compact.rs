//! The small forms of the bar.

use super::{Bar, Face, grip, moving_mark};
use crate::look::{MIC, SCREEN, primary, quiet, round, secondary, space, strong, white};
use crate::placement::{Rect, opens_down};
use crate::{icons, look, mark};
use cg_core::assistant::{Confirmation, Microphone, Order, Page};
use rune::{El, canvas, col, el, icon, row, text};

pub(super) fn view(bar: &Bar, area: (f32, f32)) -> El {
    match bar.face() {
        Face::Launcher => launcher(area),
        Face::Session => session(bar, area),
        Face::Confirmation => bar.assistant.confirmation.as_ref().map_or_else(el, |request| confirmation(bar, request)),
        Face::Consent(text) => notice(bar, text, "Share your screen to go on", area, |bar| {
            bar.order(Order::Open(Page::Composer));
        }),
        Face::Notice(text) => notice(bar, text, "Dismiss", area, |bar| bar.order(Order::DismissNotice)),
        Face::Page(_) => el(),
    }
}

/// The body of the bar: a click does `click`, a long press opens the text field, the other button
/// opens the menu, and it can be dragged.
fn body(element: El, area: (f32, f32), click: fn(&mut Bar)) -> El {
    grip(element, area, click)
        .on_long_press(|bar: &mut Bar, _, _| bar.order(Order::Open(Page::Composer)))
        .on_secondary_press(|bar: &mut Bar, _, _| bar.toggle_menu())
}

fn launcher(area: (f32, f32)) -> El {
    let talk = body(el().key("talk-mark"), area, |bar| bar.order(Order::ToggleVoice))
        .size(48.0, 40.0)
        .center()
        .a11y_hidden()
        .child(canvas(mark::still(21.0, white(1.0))).size(21.0, 21.0));
    let write = body(el().key("write"), area, |bar| bar.order(Order::Open(Page::Composer)))
        .role("button")
        .label("Control your desktop")
        .grow(1.0)
        .h_full()
        .center()
        .child(text("Control your desktop").font(look::style(13.0, 500.0)).color(white(1.0)));
    let mic = round("talk", &icons::MIC, "Talk", None).on_press(|bar: &mut Bar| bar.order(Order::ToggleVoice));
    row().w_full().h_full().items_center().child(talk).child(write).child(el().size(48.0, 40.0).center().child(mic))
}

fn session(bar: &Bar, area: (f32, f32)) -> El {
    let middle = if bar.is_busy() {
        text("Working").font(look::style(12.0, 500.0)).color(white(0.8))
    } else {
        el().size(mark::SIZE, 44.0).center().child(moving_mark(bar))
    };
    let middle = body(el().key("session"), area, |bar| bar.order(Order::Open(Page::Composer)))
        .role("button")
        .label(status(bar))
        .grow(1.0)
        .h_full()
        .center()
        .child(middle);
    row().w_full().h_full().px(7.0).items_center().child(access(bar)).child(middle).child(stop())
}

/// What a screen reader says the bar is doing.
pub(super) fn status(bar: &Bar) -> String {
    use cg_core::models::AssistantState as State;
    match &bar.assistant.state {
        State::Idle if bar.is_sharing() => "Sharing the screen".into(),
        State::Idle => "Ready".into(),
        State::AwaitingConfirmation(_) => "Review action".into(),
        state => state.label(),
    }
}

/// Shows what Cloudglide can hear and see. It opens the page where that can be changed.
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

fn notice(bar: &Bar, content: &str, hint: &str, area: (f32, f32), click: fn(&mut Bar)) -> El {
    let message = body(col().key("notice"), area, click)
        .role("button")
        .label(format!("{content}. {hint}"))
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .justify_center()
        .child(text(content.to_owned()).w_full().font(look::style(13.0, 500.0)).color(white(1.0)).wrap().max_lines(3));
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
    row().w_full().h_full().px(14.0).gap(11.0).items_center().child(start).child(message).child(end)
}

fn reason(confirmation: &Confirmation) -> &str {
    let request = &confirmation.request;
    if request.action.reason.is_empty() || request.action.is_file_drop() { &request.risk_reason } else { &request.action.reason }
}

fn answers(bar: &Bar, confirmation: &Confirmation) -> El {
    let hint = if bar.assistant.microphone == Microphone::On { confirmation.question } else { "" };
    let answer = |id: &str, approved| {
        let id = id.to_owned();
        move |bar: &mut Bar| bar.order(Order::Answer { id: id.clone(), approved })
    };
    let id = &confirmation.request.id;
    row()
        .w_full()
        .gap(10.0)
        .items_center()
        .child(quiet(hint, 12.0).truncate())
        .child(space())
        .child(secondary("cancel", "Cancel").on_press(answer(id, false)))
        .child(primary("allow", "Allow").on_press(answer(id, true)))
}

fn confirmation(bar: &Bar, confirmation: &Confirmation) -> El {
    let title = format!("Confirm in {}", confirmation.request.target_app);
    col()
        .key("confirmation")
        .w_full()
        .h_full()
        .px(16.0)
        .py(11.0)
        .justify_between()
        .child(row().w_full().gap(8.0).items_center().child(strong(title, 13.5).truncate()).child(space()).child(stop()))
        .child(quiet(reason(confirmation), 12.5).color(white(0.7)).wrap().max_lines(2))
        .child(answers(bar, confirmation))
}

/// The confirmation while the bar is open.
pub(super) fn confirmation_page(bar: &Bar) -> El {
    let Some(confirmation) = &bar.assistant.confirmation else { return el() };
    col()
        .w_full()
        .h_full()
        .padding(20.0)
        .gap(13.0)
        .child(strong(format!("Allow action in {}?", confirmation.request.target_app), 14.0))
        .child(quiet(reason(confirmation), 13.0).color(white(0.7)).wrap().max_lines(3))
        .child(space())
        .child(answers(bar, confirmation))
}

/// Appears beside the resting bar while the pointer is over it.
pub(super) fn hide_button(place: Rect) -> El {
    el().key("hide")
        .role("button")
        .label("Hide to the tray")
        .help("Hide to the tray")
        .hit()
        .absolute(place.x - 4.0, place.y - 8.0)
        .size(20.0, 20.0)
        .radius(10.0)
        .fill(look::SURFACE.alpha(1.0))
        .border(1.0, white(0.2))
        .center()
        .child(icon(&icons::CLOSE, 11.0).color(white(0.9)))
        // It lies half beside the bar, which would otherwise take it away again.
        .on_hover_change(|bar: &mut Bar, hovered, _| bar.hovered = hovered)
        .on_press(|bar: &mut Bar| bar.hide())
}

pub(super) fn menu(bar: &Bar, place: Rect, area: (f32, f32)) -> El {
    const ROW: f32 = 30.0;
    const SIZE: (f32, f32) = (190.0, 5.0 * ROW + 12.0);
    let entry = |key: &'static str, symbol, label: &'static str| {
        row()
            .key(key)
            .role("menuitem")
            .label(label)
            .w_full()
            .h(ROW)
            .px(10.0)
            .gap(10.0)
            .radius(8.0)
            .items_center()
            .hover_fill(white(0.09))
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
        item("menu-talk", &icons::MIC, "Talk", |bar| bar.order(Order::ToggleVoice))
    } else {
        item("menu-talk", &icons::MIC_OFF, "Stop listening", |bar| bar.order(Order::Stop))
    };
    let y = if opens_down(bar.corner(area), area) { place.bottom() + 6.0 } else { place.y - SIZE.1 - 6.0 };
    look::card(12.0).key("menu").role("menu").hit().absolute(place.middle()[0] - SIZE.0 / 2.0, y).size(SIZE.0, SIZE.1).child(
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
