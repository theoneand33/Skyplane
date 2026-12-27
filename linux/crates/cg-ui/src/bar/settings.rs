//! The settings.

use super::{Bar, Fields, PAGE_PADDING, agents, compact, handle, history, paused, shortcuts, voice};
use crate::look::{enabled, kit, link, primary, quiet, reachable, round, secondary, space, strong, style, white};
use crate::placement::Position;
use crate::setup::{NoteKind, SetupOrder, Update};
use crate::{icons, look};
use cg_core::assistant::{Microphone, Order, Page};
use cg_core::memory::Note;
use cg_core::routines::Routine;
use rune::{El, ScrollSpec, col, el, icon, row, text};
use rune_kit::{ScrollBar, ScrollBarStyle, SegmentedControl, Switch, TextInput};

const PAGES: [(Page, &str); 5] = [
    (Page::Agent, "Agent"),
    (Page::General, "General"),
    (Page::Access, "Access"),
    (Page::Memory, "Memory"),
    (Page::History, "History"),
];

pub(super) fn view(bar: &Bar, page: Page, area: (f32, f32), menus: &mut Vec<El>, is_still: bool) -> El {
    let content = match page {
        Page::General => general(bar, menus),
        Page::Access => access(bar, menus, is_still),
        Page::Memory => memory(bar, menus),
        Page::History => history::view(bar),
        _ => with_footer("agents", agents::list(bar, menus), agents::footer(bar)),
    };
    frame(bar, page, area).child(content)
}

fn frame(bar: &Bar, page: Page, area: (f32, f32)) -> El {
    let names = PAGES.map(|(_, name)| name);
    let stops = bar.is_active() || bar.is_sharing();
    // The buttons beside the tabs, and the gaps between everything.
    let others = if stops { 140.0 } else { 100.0 };
    let tab = ((bar.page_content() - others) / PAGES.len() as f32).min(80.0);
    let tabs = SegmentedControl::new(&names, PAGES.iter().position(|(shown, _)| *shown == page))
        .label("Settings")
        .as_tabs()
        .segment_size(tab, 28.0)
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
        .children(stops.then(compact::stop))
        .child(round("collapse", &icons::CHEVRON_DOWN, "Collapse", None).on_press(|bar: &mut Bar| bar.order(Order::Close)));
    col().w_full().h_full().padding(PAGE_PADDING).gap(13.0).child(header)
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

fn with_footer(key: &str, content: El, footer: El) -> El {
    col().w_full().grow(1.0).min_h(0.0).gap(12.0).child(scroll(key, content)).child(look::line()).child(footer)
}

/// What the menu calls the screen that Skyplane picks.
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

/// A setting that is on or off, with one text that explains it.
fn toggle(label: &'static str, detail: impl Into<String>, is_on: bool, turn: fn(&mut Bar, bool)) -> El {
    let switch =
        Switch::new(is_on).label(label).hide_label().flat().on_toggle(move |bar: &mut Bar| turn(bar, !is_on)).build(&kit());
    row()
        .w_full()
        .gap(12.0)
        .items_center()
        .child(col().grow(1.0).min_w(0.0).gap(2.0).child(strong(label, 12.5)).child(quiet(detail, 12.0).wrap()))
        .child(switch)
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
            reachable(col())
                .key(name)
                .role("radio")
                .checked(is_chosen)
                .focus_selected(is_chosen)
                .label(name)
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
    let places = row().w_full().gap(8.0).role("radiogroup").label("Position of the bar").focus_group().children(tiles);
    let content = col()
        .w_full()
        .gap(12.0)
        .child(strong("Position of the bar", 13.0))
        .child(places)
        .child(quiet("You can also drag the bar anywhere. It moves out of the way at the edges.", 12.0).wrap())
        .child(el().key("minimal-row").w_full().child(toggle(
            "Minimal mode",
            "Show only the mark until you point at it.",
            bar.setup.minimal,
            |bar, is_on| bar.set_up(SetupOrder::UseMinimal(is_on)),
        )))
        .children(screen(bar, menus))
        .child(el().key("updates-row").w_full().child(toggle(
            "Automatic updates",
            if bar.setup.installs_updates {
                "Download new versions, and install them the next time Skyplane starts."
            } else {
                "Look for new versions, and tell you when one is out."
            },
            bar.setup.automatic_updates,
            |bar, is_on| bar.set_up(SetupOrder::UseAutomaticUpdates(is_on)),
        )));
    with_footer("general", content, version(bar))
}

/// Which version this is, and what is known about a newer one.
fn version(bar: &Bar) -> El {
    let this = env!("CARGO_PKG_VERSION");
    let said = match &bar.setup.update {
        Update::Unknown => format!("Skyplane {this} for {}", cg_core::system::NAME),
        Update::Checking => "Checking for updates…".into(),
        Update::Latest => format!("Skyplane {this} is the latest version."),
        Update::Out(version) => format!("Skyplane {version} is out. Update it the way you installed it."),
        Update::Arriving { version, share } => format!("Downloading Skyplane {version}… {}", voice::percent(*share)),
        Update::Ready { version, note } => format!("Skyplane {version} is ready. {}", note.unwrap_or_default()),
        Update::Installing(version) => format!("Installing Skyplane {version}…"),
        Update::Failed(problem) => problem.clone(),
    };
    let button = match &bar.setup.update {
        Update::Checking | Update::Arriving { .. } | Update::Installing(_) => None,
        Update::Ready { .. } => {
            Some(primary("install-update", "Restart to update").on_press(|bar: &mut Bar| bar.set_up(SetupOrder::InstallUpdate)))
        }
        Update::Unknown | Update::Latest | Update::Out(_) | Update::Failed(_) => {
            Some(link("check-updates", "Check for updates").on_press(|bar: &mut Bar| bar.set_up(SetupOrder::CheckForUpdates)))
        }
    };
    // As high as with the button, so that nothing moves when it comes.
    let said = quiet(said.trim_end().to_owned(), 12.0).role("status").wrap().grow(1.0).min_w(0.0);
    row().key("version").w_full().min_h(30.0).gap(12.0).items_center().child(said).children(button)
}

fn access(bar: &Bar, menus: &mut Vec<El>, is_still: bool) -> El {
    let remembers = bar.assistant.remembers_sharing;
    let detail = format!(
        "Share the screen with {} whenever you talk or send an instruction, without asking in Skyplane.",
        bar.setup.model()
    );
    let context = toggle("Live screen context", detail, remembers, |bar, is_on| bar.order(Order::RememberSharing(is_on)));
    let review = toggle(
        "Edit before sending",
        "Put what you say into the text field, where you can fix a word before you send it.",
        bar.assistant.reviews_speech,
        |bar, is_on| bar.order(Order::ReviewSpeech(is_on)),
    );
    let sharing = if bar.is_sharing() {
        let end = secondary("end", "End session").on_press(|bar: &mut Bar| bar.order(Order::Stop));
        row()
            .gap(12.0)
            .child(primary("stop-sharing", "Stop sharing").on_press(|bar: &mut Bar| bar.order(Order::StopSharing)))
            .children(bar.is_active().then_some(end))
    } else {
        let is_ready = bar.setup.has_voice() && bar.assistant.microphone == Microphone::Off;
        let label = if remembers { "Share & listen" } else { "Share once & listen" };
        row().child(enabled(primary("listen", label), is_ready, |bar: &mut Bar| {
            bar.order(Order::ShareScreen(None));
            bar.order(Order::ToggleVoice);
        }))
    };
    let explanation =
        format!("While sharing, {} receives screenshots and visible context. {}", bar.setup.model(), crate::words::HOW_IT_ASKS);
    let explanation = bar.problem().map_or_else(|| quiet(explanation, 12.0).wrap(), voice::problem);
    let content = col()
        .w_full()
        .gap(11.0)
        .child(voice::setting(bar, menus, is_still))
        .child(el().key("review-row").w_full().child(review))
        .child(look::line())
        .child(paused::list(bar))
        .child(look::line())
        .child(shortcuts::list(bar))
        .child(look::line())
        .child(context)
        .child(explanation)
        .child(sharing);
    scroll("access", content)
}

/// The kinds of notes that can be written on the page.
const KINDS: [(NoteKind, &str, &str); 4] = [
    (NoteKind::Preference, "Preference", "Preferences"),
    (NoteKind::General, "General", "General"),
    (NoteKind::Task, "Task", "Current task"),
    (NoteKind::Word, "Word", "Words"),
];

fn memory(bar: &Bar, menus: &mut Vec<El>) -> El {
    let chosen = bar.fields.note_kind.unwrap_or(NoteKind::Preference);
    let names = KINDS.map(|(_, name, _)| name);
    let current = KINDS.iter().find(|(kind, ..)| *kind == chosen).map(|(_, name, _)| *name);
    let kind = agents::select(bar, "note-kind".into(), "Kind of note", &names, current, |bar, name| {
        bar.fields.note_kind = KINDS.iter().find(|(_, shown, _)| *shown == name).map(|(kind, ..)| *kind);
    });
    let name = TextInput::new(&bar.fields.note_name)
        .label("Name")
        .placeholder("Name")
        .width(Some(110.0))
        .on_edit(|bar: &mut Bar| &mut bar.fields.note_name)
        .on_submit(|bar: &mut Bar, _| remember(bar))
        .build(&kit())
        .key("note-name");
    let (label, placeholder) = if chosen == NoteKind::Word {
        ("What it is heard as", "Heard as… (optional)")
    } else {
        ("What to remember", "Remember…")
    };
    let content = TextInput::new(&bar.fields.note_text)
        .label(label)
        .placeholder(placeholder)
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
        .child(enabled(primary("add-note", "Add"), bar.fields.has_note(), remember));
    let [preferences, general, task, words] = KINDS.map(|(kind, _, title)| {
        let none =
            if kind == NoteKind::Word { "Say “learn the word” and a name that is often misheard." } else { "No notes" };
        notes(bar, kind, title, none)
    });
    let routines = notes(bar, NoteKind::Routine, "Routines", "Say “teach a routine” to add one.");
    let problem = bar.setup.note_problem.as_deref().map(voice::problem);
    let form = col().w_full().gap(4.0).child(form).children(problem).children(undo(bar));
    col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(10.0)
        .child(form)
        .child(scroll("notes", col().w_full().gap(10.0).children([preferences, general, routines, words, task])))
}

impl Fields {
    /// The note the user is writing.
    pub(super) fn note(&self) -> (NoteKind, String, String) {
        let kind = self.note_kind.unwrap_or(NoteKind::Preference);
        (kind, self.note_name.text.trim().to_owned(), self.note_text.text.trim().to_owned())
    }

    /// Whether it can be saved. A word needs nothing but itself.
    fn has_note(&self) -> bool {
        let (kind, name, text) = self.note();
        !name.is_empty() && (kind == NoteKind::Word || !text.is_empty())
    }
}

/// What was deleted, in words.
pub(super) fn deleted(notes: &[Note]) -> Option<String> {
    match notes {
        [] => None,
        [note] => Some(format!("Deleted “{}”.", note.key)),
        notes => Some(format!("Deleted {} notes.", notes.len())),
    }
}

fn undo(bar: &Bar) -> Option<El> {
    let deleted = deleted(&bar.setup.forgotten)?;
    let undo = link("undo", "Undo").on_press(|bar: &mut Bar| bar.set_up(SetupOrder::RestoreNotes));
    Some(row().w_full().gap(6.0).items_center().child(quiet(deleted, 12.0).truncate()).child(undo))
}

fn remember(bar: &mut Bar) {
    if bar.fields.has_note() {
        let (kind, name, text) = bar.fields.note();
        bar.fields.is_saving_note = true;
        bar.set_up(SetupOrder::Remember { kind, name, text });
    }
}

fn notes(bar: &Bar, kind: NoteKind, title: &str, none: &'static str) -> El {
    let notes: Vec<_> = bar.setup.notes.iter().filter(|note| kind.holds(note)).collect();
    // The notes of a task go away with it.
    let clear = (kind != NoteKind::Task && !notes.is_empty()).then(|| {
        link(&format!("clear-{title}"), "Clear")
            .h(24.0)
            .label(format!("Clear {title}"))
            .on_press(move |bar: &mut Bar| bar.set_up(SetupOrder::ForgetAll(kind)))
    });
    let heading = row()
        .w_full()
        .h(24.0)
        .items_center()
        .child(text(title.to_owned()).role("heading").font(style(12.0, 600.0)).color(white(0.6)))
        .child(space())
        .children(clear);
    let group = col().w_full().gap(4.0).child(heading);
    if notes.is_empty() {
        return group.child(quiet(none, 12.0));
    }
    group.children(notes.into_iter().map(note))
}

fn note(note: &Note) -> El {
    let id = note.id.clone();
    let content = Routine::read(note).map_or_else(|| note.content.clone(), |routine| routine.outline());
    let forget = reachable(el())
        .key(format!("forget-{id}"))
        .role("button")
        .label(format!("Forget {}", note.key))
        .help("Forget")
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
        .child(strong(note.key.clone(), 12.0).wrap().max_w(150.0))
        .child(quiet(content, 12.0).color(white(0.78)).wrap().grow(1.0).min_w(0.0))
        .child(forget)
}
