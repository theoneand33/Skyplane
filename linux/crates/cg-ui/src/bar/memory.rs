//! The notes, words and routines that Skyplane keeps, and a form for new ones.

use super::Bar;
use super::parts::{list_row, problem, scroll, select, small_button};
use crate::icons;
use crate::look::{enabled, kit, link, primary, quiet, space, strong, style, white};
use crate::setup::{NoteKind, SetupOrder, SetupView};
use cg_core::memory::Note;
use cg_core::routines::Routine;
use cg_core::vocabulary::Word;
use rune::{El, TextEdit, col, el, row, text};
use rune_kit::TextInput;

/// The kinds of notes that can be written on the page.
const KINDS: [(NoteKind, &str, &str); 4] = [
    (NoteKind::Preference, "Preference", "Preferences"),
    (NoteKind::General, "General", "General"),
    (NoteKind::Task, "Task", "Current task"),
    (NoteKind::Word, "Word", "Words"),
];

pub(super) fn view(bar: &Bar, menus: &mut Vec<El>) -> El {
    let chosen = bar.fields.note.kind.unwrap_or(NoteKind::Preference);
    let names = KINDS.map(|(_, name, _)| name);
    let current = KINDS.iter().find(|(kind, ..)| *kind == chosen).map(|(_, name, _)| *name);
    let kind = select(bar, "note-kind".into(), "Kind of note", &names, current, |bar, name| {
        bar.fields.note.kind = KINDS.iter().find(|(_, shown, _)| *shown == name).map(|(kind, ..)| *kind);
    });
    let name = TextInput::new(&bar.fields.note.name)
        .label("Name")
        .placeholder("Name")
        .width(Some(110.0))
        .on_edit(|bar: &mut Bar| &mut bar.fields.note.name)
        .on_submit(|bar: &mut Bar, _| remember(bar))
        .build(&kit())
        .key("note-name");
    let (label, placeholder) = if chosen == NoteKind::Word {
        ("What it is heard as", "Heard as… (optional)")
    } else {
        ("What to remember", "Remember…")
    };
    let content = TextInput::new(&bar.fields.note.text)
        .label(label)
        .placeholder(placeholder)
        .width(None)
        .on_edit(|bar: &mut Bar| &mut bar.fields.note.text)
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
        .child(enabled(primary("add-note", "Add"), bar.fields.note.is_complete(), remember));
    let [preferences, general, task, words] = KINDS.map(|(kind, _, title)| {
        let none =
            if kind == NoteKind::Word { "Say “learn the word” and a name that is often misheard." } else { "No notes" };
        notes(bar, kind, title, none)
    });
    let routines = notes(bar, NoteKind::Routine, "Routines", "Say “teach a routine” to add one.");
    let failure = bar.setup.note_problem.as_deref().map(problem);
    let form = col().w_full().gap(4.0).child(form).children(failure).children(undo(bar));
    col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(10.0)
        .child(form)
        .child(scroll("notes", col().w_full().gap(10.0).children([preferences, general, routines, words, task])))
}

/// The note the user is writing.
#[derive(Default)]
pub(super) struct Form {
    kind: Option<NoteKind>,
    name: TextEdit,
    text: TextEdit,
    /// Whether the user has asked to save it, and it is not known yet how that went.
    is_saving: bool,
}

impl Form {
    fn note(&self) -> (NoteKind, String, String) {
        let kind = self.kind.unwrap_or(NoteKind::Preference);
        (kind, self.name.text.trim().to_owned(), self.text.text.trim().to_owned())
    }

    /// Whether it can be saved. A word needs nothing but itself.
    fn is_complete(&self) -> bool {
        let (kind, name, text) = self.note();
        !name.is_empty() && (kind == NoteKind::Word || !text.is_empty())
    }

    /// Clears it once it is saved. Until then the user can correct it.
    pub(super) fn setup_changed(&mut self, now: &SetupView) {
        if !std::mem::take(&mut self.is_saving) {
            return;
        }
        let (kind, name, text) = self.note();
        // A word is kept in its own form.
        let (name, text) = match Word::new(&name, &text) {
            Ok(word) if kind == NoteKind::Word => (word.text, word.heard.join(", ")),
            _ => (name, text),
        };
        if now.notes.iter().any(|note| kind.holds(note) && note.key == name && note.content == text) {
            self.name.replace_text("");
            self.text.replace_text("");
        } else {
            // Other news can come first.
            self.is_saving = now.note_problem.is_none();
        }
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
    if bar.fields.note.is_complete() {
        let (kind, name, text) = bar.fields.note.note();
        bar.fields.note.is_saving = true;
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
    let forget = small_button(format!("forget-{id}"), &icons::TRASH, format!("Forget {}", note.key), "Forget")
        .on_press(move |bar: &mut Bar| bar.set_up(SetupOrder::Forget(id.clone())));
    list_row()
        .py(4.0)
        .child(strong(note.key.clone(), 12.0).wrap().max_w(150.0))
        .child(quiet(content, 12.0).color(white(0.78)).wrap().grow(1.0).min_w(0.0))
        .child(forget)
}
