//! The settings.

use super::{Bar, agents, compact, handle, voice};
use crate::look::{enabled, kit, link, primary, quiet, round, secondary, space, strong, style, white};
use crate::placement::Position;
use crate::setup::{NoteKind, SetupOrder};
use crate::{icons, look};
use cg_core::assistant::{Microphone, Order, Page};
use cg_core::memory::Note;
use rune::{El, ScrollSpec, col, el, icon, row, text};
use rune_kit::{SegmentedControl, Switch, TextInput};

const PAGES: [(Page, &str); 4] =
    [(Page::Agent, "Agent"), (Page::General, "General"), (Page::Access, "Access"), (Page::Memory, "Memory")];

pub(super) fn view(bar: &Bar, page: Page, area: (f32, f32), menus: &mut Vec<El>) -> El {
    let content = match page {
        Page::General => general(bar, menus),
        Page::Access => access(bar, menus),
        Page::Memory => memory(bar, menus),
        _ => return frame(bar, page, area).child(scroll("agents", agents::list(bar, menus))).child(agents::footer(bar)),
    };
    frame(bar, page, area).child(content)
}

fn frame(bar: &Bar, page: Page, area: (f32, f32)) -> El {
    let names = PAGES.map(|(_, name)| name);
    let tabs = SegmentedControl::new(&names, PAGES.iter().position(|(shown, _)| *shown == page))
        .label("Settings")
        .as_tabs()
        .segment_size(80.0, 28.0)
        .on_pick(|bar: &mut Bar, index, _| bar.order(Order::Open(PAGES[index].0)))
        .build(&kit());
    let header = handle(bar, row().key("grip"), area)
        .w_full()
        .h(30.0)
        .gap(10.0)
        .items_center()
        .child(round("back", &icons::CHEVRON_LEFT, "Back", None).on_press(|bar: &mut Bar| bar.order(Order::Open(Page::Composer))))
        .child(space())
        .child(tabs)
        .child(space())
        .children((bar.is_active() || bar.is_sharing()).then(compact::stop))
        .child(round("collapse", &icons::CHEVRON_DOWN, "Collapse", None).on_press(|bar: &mut Bar| bar.order(Order::Close)));
    col().w_full().h_full().padding(20.0).gap(13.0).child(header)
}

pub(super) fn scroll(key: &str, content: El) -> El {
    col().key(key.to_owned()).w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(content)
}

/// What the menu calls the screen that Cloudglide picks.
const ANY_SCREEN: &str = "Automatic";

/// Lets the user choose the screen of the bar, if there is a choice.
fn screen(bar: &Bar, menus: &mut Vec<El>) -> Option<El> {
    if bar.screens.len() < 2 {
        return None;
    }
    let names: Vec<&str> = [ANY_SCREEN].into_iter().chain(bar.screens.iter().map(String::as_str)).collect();
    // One that is not connected now stays chosen for later, but the bar is elsewhere.
    let chosen = bar.setup.screen.as_deref().filter(|chosen| names.contains(chosen)).unwrap_or(ANY_SCREEN);
    let menu = agents::select(bar, "screen".into(), "Screen of the bar", &names, Some(chosen), |bar, name| {
        bar.set_up(SetupOrder::UseScreen((name != ANY_SCREEN).then(|| name.to_owned())));
    });
    let menu = menu.width(150.0).build(&kit(), menus);
    Some(
        row()
            .key("screen-row")
            .w_full()
            .items_center()
            .child(strong("Screen", 13.0))
            .child(space())
            .child(el().key("screen-menu").child(menu)),
    )
}

fn general(bar: &Bar, menus: &mut Vec<El>) -> El {
    let places = [
        (Position::BottomLeft, "Bottom left", (4.0, 34.0)),
        (Position::BottomCenter, "Bottom center", (23.0, 34.0)),
        (Position::BottomRight, "Bottom right", (42.0, 34.0)),
        (Position::TopCenter, "Top center", (23.0, 5.0)),
    ];
    let tiles =
        places.map(|(position, name, spot)| {
            let is_chosen = bar.setup.position == position;
            let screen =
                el().size(66.0, 44.0).radius(8.0).fill(white(0.06)).border(1.0, white(if is_chosen { 0.7 } else { 0.16 })).child(
                    el().absolute(spot.0, spot.1).size(20.0, 5.0).radius(2.5).fill(white(if is_chosen { 1.0 } else { 0.5 })),
                );
            col()
                .key(name)
                .role("radio")
                .label(name)
                .focusable(true)
                .grow(1.0)
                .py(12.0)
                .gap(8.0)
                .radius(14.0)
                .items_center()
                .fill(white(if is_chosen { 0.10 } else { 0.0 }))
                .hover_fill(white(0.07))
                .child(screen)
                .child(text(name).font(style(12.0, 500.0)).color(white(if is_chosen { 1.0 } else { 0.65 })))
                .on_press(move |bar: &mut Bar| bar.move_to(position))
        });
    col()
        .w_full()
        .grow(1.0)
        .gap(12.0)
        .child(strong("Position of the bar", 13.0))
        .child(row().w_full().gap(8.0).children(tiles))
        .child(quiet("You can also drag the bar anywhere. It moves out of the way at the edges.", 12.0).wrap())
        .children(screen(bar, menus))
        .child(space())
        .child(quiet(concat!("Cloudglide ", env!("CARGO_PKG_VERSION"), " for Linux"), 11.5))
}

fn access(bar: &Bar, menus: &mut Vec<El>) -> El {
    let shortcuts = if bar.setup.shortcuts.is_empty() {
        row().child(quiet("No global shortcuts. Use the buttons of the bar.", 12.0))
    } else {
        let entry = |shortcut: &crate::setup::Shortcut| {
            row().gap(7.0).child(quiet(shortcut.name, 12.0)).child(strong(shortcut.keys.clone(), 12.0))
        };
        row().gap(18.0).children(bar.setup.shortcuts.iter().map(entry))
    };
    let remembers = bar.assistant.remembers_sharing;
    let switch = Switch::new(remembers)
        .label("Live screen context")
        .hide_label()
        .flat()
        .on_toggle(move |bar: &mut Bar| bar.order(Order::RememberSharing(!remembers)))
        .build(&kit());
    let detail = "Keep the screen ready during voice sessions so requests respond immediately.";
    let context = row()
        .w_full()
        .gap(12.0)
        .items_center()
        .child(col().grow(1.0).min_w(0.0).gap(2.0).child(strong("Live screen context", 12.5)).child(quiet(detail, 12.0).wrap()))
        .child(switch);
    let sharing = if bar.is_sharing() {
        let end = secondary("end", "End session").on_press(|bar: &mut Bar| bar.order(Order::Stop));
        row()
            .gap(12.0)
            .child(primary("stop-sharing", "Stop sharing").on_press(|bar: &mut Bar| bar.order(Order::StopSharing)))
            .children(bar.is_active().then_some(end))
    } else {
        let is_ready = bar.setup.has_voice() && bar.assistant.microphone == Microphone::Off;
        let label = if remembers { "Start listening" } else { "Share once & listen" };
        row().child(enabled(primary("listen", label), is_ready).on_press(move |bar: &mut Bar| {
            if is_ready {
                bar.order(Order::ShareScreen(None));
                bar.order(Order::ToggleVoice);
            }
        }))
    };
    let explanation = format!(
        "While sharing, {} receives screenshots and visible context. The desktop asks what you want to share.",
        bar.setup.model()
    );
    let explanation = bar.problem().map_or_else(|| quiet(explanation, 12.0).wrap(), voice::problem);
    let content = col()
        .w_full()
        .gap(13.0)
        .child(voice::setting(bar, menus))
        .child(look::line())
        .child(shortcuts)
        .child(context)
        .child(look::line())
        .child(explanation)
        .child(sharing);
    scroll("access", content)
}

const KINDS: [(NoteKind, &str, &str); 3] = [
    (NoteKind::Preference, "Preference", "Preferences"),
    (NoteKind::General, "General", "General"),
    (NoteKind::Task, "Task", "Current task"),
];

fn memory(bar: &Bar, menus: &mut Vec<El>) -> El {
    let chosen = bar.fields.note_kind.unwrap_or(NoteKind::Preference);
    let names = KINDS.map(|(_, name, _)| name);
    let current = KINDS.iter().find(|(kind, ..)| *kind == chosen).map(|(_, name, _)| *name);
    let kind = agents::select(bar, "note-kind".into(), "Kind of note", &names, current, |bar, name| {
        bar.fields.note_kind = KINDS.iter().find(|(_, shown, _)| *shown == name).map(|(kind, ..)| *kind);
    });
    let is_complete = !bar.fields.note_name.text.trim().is_empty() && !bar.fields.note_text.text.trim().is_empty();
    let name = TextInput::new(&bar.fields.note_name)
        .label("Name")
        .placeholder("Name")
        .width(Some(110.0))
        .on_edit(|bar: &mut Bar| &mut bar.fields.note_name)
        .on_submit(|bar: &mut Bar, _| remember(bar))
        .build(&kit())
        .key("note-name");
    let content = TextInput::new(&bar.fields.note_text)
        .label("What to remember")
        .placeholder("Remember…")
        .width(None)
        .on_edit(|bar: &mut Bar| &mut bar.fields.note_text)
        .on_submit(|bar: &mut Bar, _| remember(bar))
        .build(&kit())
        .key("note-text");
    let form = row()
        .w_full()
        .gap(8.0)
        .items_center()
        .child(kind.width(112.0).build(&kit(), menus))
        .child(name)
        .child(el().grow(1.0).min_w(0.0).child(content))
        .child(enabled(primary("add-note", "Add"), is_complete).on_press(remember));
    let groups = KINDS.map(|(kind, _, title)| notes(bar, kind, title));
    let problem = bar.setup.note_problem.as_deref().map(voice::problem);
    let form = col().w_full().gap(4.0).child(form).children(problem);
    col().w_full().grow(1.0).min_h(0.0).gap(10.0).child(form).child(scroll("notes", col().w_full().gap(10.0).children(groups)))
}

fn remember(bar: &mut Bar) {
    let kind = bar.fields.note_kind.unwrap_or(NoteKind::Preference);
    let name = bar.fields.note_name.text.trim().to_owned();
    let text = bar.fields.note_text.text.trim().to_owned();
    if !name.is_empty() && !text.is_empty() {
        bar.fields.note_name.replace_text("");
        bar.fields.note_text.replace_text("");
        bar.set_up(SetupOrder::Remember { kind, name, text });
    }
}

fn notes(bar: &Bar, kind: NoteKind, title: &str) -> El {
    let notes: Vec<_> = bar.setup.notes.iter().filter(|note| kind.holds(note)).collect();
    // The notes of a task go away with it.
    let clear = (kind != NoteKind::Task && !notes.is_empty()).then(|| {
        link(&format!("clear-{title}"), "Clear")
            .h(18.0)
            .label(format!("Clear {title}"))
            .on_press(move |bar: &mut Bar| bar.set_up(SetupOrder::ForgetAll(kind)))
    });
    let heading = row()
        .w_full()
        .h(18.0)
        .items_center()
        .child(text(title.to_owned()).font(style(11.5, 600.0)).color(white(0.6)))
        .child(space())
        .children(clear);
    let group = col().w_full().gap(4.0).child(heading);
    if notes.is_empty() {
        return group.child(quiet("No notes", 12.0).color(white(0.4)));
    }
    group.children(notes.into_iter().map(note))
}

fn note(note: &Note) -> El {
    let id = note.id.clone();
    let forget = el()
        .key(format!("forget-{id}"))
        .role("button")
        .label(format!("Forget {}", note.key))
        .focusable(true)
        .size(24.0, 24.0)
        .radius(12.0)
        .center()
        .hover_fill(white(0.12))
        .child(icon(&icons::TRASH, 13.0).color(white(0.6)))
        .on_press(move |bar: &mut Bar| bar.set_up(SetupOrder::Forget(id.clone())));
    row()
        .w_full()
        .px(10.0)
        .py(4.0)
        .gap(9.0)
        .radius(9.0)
        .items_center()
        .fill(white(0.06))
        .child(strong(note.key.clone(), 12.0))
        .child(quiet(note.content.clone(), 12.0).color(white(0.78)).wrap().max_lines(2).grow(1.0).min_w(0.0))
        .child(forget)
}
