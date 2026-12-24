//! What Skyplane heard and did, for the user to read.

use super::{Bar, settings, voice};
use crate::look::{link, quiet, secondary, space, strong, style, white};
use crate::setup::SetupOrder;
use crate::{icons, look};
use cg_core::memory::{LogEntry, LogKind};
use rune::{El, Tx, col, icon, row, text};

/// One width for all times, so that the texts begin at the same place.
const TIME: f32 = 38.0;
/// A longer name of an application takes several lines.
const APP: f32 = 110.0;

pub(super) fn view(bar: &Bar) -> El {
    let entries = &bar.setup.history;
    let problem = bar.setup.history_problem.as_deref().map(voice::problem);
    let list = if entries.is_empty() {
        quiet("Nothing yet. What you say and type here is listed with every click and key press.", 12.0).wrap()
    } else {
        let days = entries.chunk_by(|one, next| one.day == next.day);
        col().w_full().gap(10.0).children(days.map(day))
    };
    col().w_full().grow(1.0).min_h(0.0).gap(10.0).child(heading(bar)).children(problem).child(settings::scroll("history", list))
}

/// What the page is, and the button that empties it after a question.
fn heading(bar: &Bar) -> El {
    let place = row().w_full().h(28.0).gap(8.0).items_center();
    if bar.fields.clearing_history {
        // It is where "Clear" was, so that a double click deletes nothing.
        let keep = secondary("history-keep", "Keep").label("Keep the history");
        let clear = secondary("history-delete", "Delete all").label("Delete all of the history");
        return place
            .child(quiet("Delete the whole history?", 12.0))
            .child(space())
            .child(clear.on_press(|bar: &mut Bar| {
                bar.fields.clearing_history = false;
                bar.set_up(SetupOrder::ClearHistory);
            }))
            .child(keep.on_press(|bar: &mut Bar| bar.fields.clearing_history = false));
    }
    let clear = (!bar.setup.history.is_empty()).then(|| {
        link("history-clear", "Clear").label("Clear the history").on_press(|bar: &mut Bar, tx: &mut Tx| {
            bar.fields.clearing_history = true;
            tx.focus_when_shown("history-keep", tx.focus_visible());
        })
    });
    place.child(quiet("Latest first. The history stays on this computer.", 12.0)).child(space()).children(clear)
}

fn day(entries: &[LogEntry]) -> El {
    let title = text(entries[0].day.clone()).role("heading").font(style(12.0, 600.0)).color(white(0.6));
    col().w_full().gap(6.0).child(title).children(entries.iter().map(entry))
}

fn entry(entry: &LogEntry) -> El {
    let (symbol, what) = match entry.kind {
        LogKind::Heard => (&icons::MIC, strong(format!("Heard “{}”", entry.text), 12.0)),
        LogKind::Asked => (&icons::KEYBOARD, strong(format!("You wrote “{}”", entry.text), 12.0)),
        LogKind::Action => (&icons::POINTER, quiet(entry.text.clone(), 12.0).color(white(0.78))),
    };
    let app = (!entry.app.is_empty()).then(|| quiet(entry.app.clone(), 12.0).wrap().max_w(APP));
    let problem = entry.problem.clone().map(|problem| quiet(problem, 12.0).color(look::WARNING).wrap());
    let content = col().grow(1.0).min_w(0.0).gap(1.0).child(what.wrap()).children(problem);
    row()
        .key(format!("history-{}", entry.id))
        .w_full()
        .gap(9.0)
        .child(quiet(entry.time.clone(), 12.0).w(TIME))
        .child(icon(symbol, 13.0).color(white(0.55)))
        .child(content)
        .children(app)
}
