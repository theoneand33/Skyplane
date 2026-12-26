//! Parts of pages that belong to no page in particular.

use super::Bar;
use crate::look::{self, quiet, reachable, white};
use rune::{El, Icon, ScrollSpec, Tx, col, el, icon, row};
use rune_kit::{ScrollBar, ScrollBarStyle, Select, SelectAppearance};

/// What the user is asked before something goes away for good. There is one question at most, and leaving the page
/// takes it back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Question {
    /// The key of the agent with this id.
    RemoveKey(String),
    /// The key of the chosen speech service, and the address of the user's own server.
    ForgetVoice,
    ClearHistory,
}

/// The answers to a question. `keep` is where the button was that asked, so that a double click deletes nothing.
pub(super) fn answers(keep: El, delete: El, act: impl Fn(&mut Bar) + 'static) -> [El; 2] {
    let delete = delete.on_press(move |bar: &mut Bar| {
        bar.fields.asking = None;
        act(bar);
    });
    [delete, keep.on_press(|bar: &mut Bar| bar.fields.asking = None)]
}

/// Asks `question` when `button` is pressed, and goes to the answer with the key `keep`, which changes nothing.
pub(super) fn asks(button: El, question: Question, keep: impl Into<String>) -> El {
    let keep = keep.into();
    button.on_press(move |bar: &mut Bar, tx: &mut Tx| {
        bar.fields.asking = Some(question.clone());
        tx.focus_when_shown(keep.clone(), tx.focus_visible());
    })
}

pub(super) fn scroll(key: &str, content: El) -> El {
    const FADE: f32 = 20.0;
    let thumb = ScrollBarStyle::native(white(0.36), white(0.6)).always_visible();
    // It cuts off what is outside of it, so it leaves room for the focus ring.
    let area = col().key(key.to_owned()).mx(-look::RING).my(-look::RING).padding(look::RING).grow(1.0).min_h(0.0);
    area.scroll(ScrollSpec { stick_bottom: false })
        .scroll_edge_fade(FADE)
        .scroll_margin(FADE)
        .child(content)
        .scroll_bar_styled(thumb)
}

pub(super) fn problem(message: &str) -> El {
    quiet(message, 12.0).key("problem").color(look::WARNING).wrap()
}

/// A menu that opens from a field. `choose` gets the text of the option.
pub(super) fn select<T: AsRef<str>>(
    bar: &Bar,
    key: String,
    label: &str,
    options: &[T],
    current: Option<&str>,
    choose: impl Fn(&mut Bar, &str) + Clone + 'static,
) -> Select {
    let id = key.clone();
    Select::new(key.clone(), options)
        .label(label)
        .current(current)
        .appearance(SelectAppearance::Field)
        .open(bar.fields.open_select.as_ref() == Some(&key))
        .on_toggle(move |bar: &mut Bar| {
            let open = &mut bar.fields.open_select;
            *open = if open.as_ref() == Some(&id) { None } else { Some(id.clone()) };
        })
        .on_close(|bar: &mut Bar| bar.fields.open_select = None)
        .on_choose(move |bar: &mut Bar, option, _| {
            bar.fields.open_select = None;
            choose(bar, option);
        })
}

/// A small button with nothing but a picture, at the end of a row.
pub(super) fn small_button(key: String, picture: &'static Icon, label: String, help: &str) -> El {
    reachable(el())
        .key(key)
        .role("button")
        .label(label)
        .help(help)
        .size(24.0, 24.0)
        .radius(12.0)
        .center()
        .hover_fill(white(0.12))
        .child(icon(picture, 13.0).color(white(0.6)))
}

/// One thing in a list of what the user has.
pub(super) fn list_row() -> El {
    row().w_full().px(10.0).gap(9.0).radius(9.0).items_center().fill(white(0.06))
}
