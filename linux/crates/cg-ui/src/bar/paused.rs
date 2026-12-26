//! The applications that Skyplane keeps out of, and a field that finds more of them.

use super::Bar;
use crate::icons;
use crate::look::{kit, quiet, reachable, strong, white};
use crate::setup::{App, SetupOrder};
use cg_core::text::fold;
use rune::{El, TextEdit, col, el, icon, row};
use rune_kit::TextInput;

/// More are found by typing more of the name.
const MOST_FOUND: usize = 4;

pub(super) fn list(bar: &Bar) -> El {
    let field = TextInput::new(&bar.fields.paused_app)
        .label("App to pause")
        .placeholder("Find an app to pause")
        .width(None)
        .on_edit(|bar: &mut Bar| &mut bar.fields.paused_app)
        .on_submit(|bar: &mut Bar, _| {
            let only = match &found(bar)[..] {
                [only] => Some(only.id.clone()),
                _ => None,
            };
            if let Some(id) = only {
                pause(bar, id);
            }
        })
        .build(&kit())
        .key("paused-app");
    let about = "Skyplane does not look at these apps or control them. It takes no picture of a screen where one is open.";
    col()
        .key("paused-apps")
        .w_full()
        .gap(6.0)
        .child(strong("Paused apps", 12.5))
        .child(quiet(about, 12.0).wrap())
        .children(bar.setup.paused_apps.iter().map(paused))
        .child(field)
        .children(suggestions(bar))
}

/// The applications with what the user has typed in their name.
fn found(bar: &Bar) -> Vec<&App> {
    let typed = fold(bar.fields.paused_app.text.trim());
    if typed.is_empty() {
        return Vec::new();
    }
    bar.setup.apps.iter().filter(|app| fold(&app.name).contains(&typed)).collect()
}

fn pause(bar: &mut Bar, id: String) {
    bar.fields.paused_app = TextEdit::default();
    bar.set_up(SetupOrder::PauseApp(id));
}

fn suggestions(bar: &Bar) -> Vec<El> {
    let found = found(bar);
    if found.is_empty() && !bar.fields.paused_app.text.trim().is_empty() {
        let none = if bar.setup.apps.is_empty() {
            "No apps have been found yet."
        } else {
            "No other app has this name. Skyplane always keeps out of password managers."
        };
        return vec![quiet(none, 12.0).role("status").wrap()];
    }
    found.into_iter().take(MOST_FOUND).map(suggestion).collect()
}

fn suggestion(app: &App) -> El {
    let id = app.id.clone();
    reachable(row().key(format!("pause-{id}")))
        .role("button")
        .label(format!("Pause {}", app.name))
        .w_full()
        .h(28.0)
        .px(10.0)
        .gap(9.0)
        .radius(9.0)
        .items_center()
        .hover_fill(white(0.12))
        .child(strong(app.name.clone(), 12.0).truncate().grow(1.0).min_w(0.0))
        .child(quiet("Pause", 12.0))
        .on_press(move |bar: &mut Bar| pause(bar, id.clone()))
}

fn paused(app: &App) -> El {
    let id = app.id.clone();
    let resume = reachable(el())
        .key(format!("resume-{id}"))
        .role("button")
        .label(format!("Resume {}", app.name))
        .help("Resume")
        .size(24.0, 24.0)
        .radius(12.0)
        .center()
        .hover_fill(white(0.12))
        .child(icon(&icons::CLOSE, 13.0).color(white(0.6)))
        .on_press(move |bar: &mut Bar| bar.set_up(SetupOrder::ResumeApp(id.clone())));
    row()
        .w_full()
        .px(10.0)
        .py(2.0)
        .gap(9.0)
        .radius(9.0)
        .items_center()
        .fill(white(0.06))
        .child(strong(app.name.clone(), 12.0).truncate().grow(1.0).min_w(0.0))
        .child(resume)
}
