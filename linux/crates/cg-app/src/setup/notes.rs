//! The notes and the history, which the user can read and delete.

use super::Setup;
use cg_core::assistant::Page;
use cg_core::memory::{MemoryError, MemoryScope, MemoryStore, Note};
use cg_core::vocabulary::Word;
use cg_ui::setup::{NoteKind, SetupOrder};

impl Setup {
    pub(super) fn obey_notes(&mut self, order: SetupOrder) {
        match order {
            SetupOrder::Remember { kind: NoteKind::Word, name, text } => {
                let saved = Word::new(&name, &text).and_then(|word| word.save(&self.parts.memory));
                self.noted(saved.map_err(|error| error.to_string()));
            }
            SetupOrder::Remember { kind, name, text } => {
                let saved = match self.scope(kind) {
                    Some(scope) => self.parts.memory.upsert_note(scope, &name, &text).map_err(|error| error.to_string()),
                    None => Err("There is no task yet to keep this note with. Save it as General instead.".into()),
                };
                self.noted(saved);
            }
            SetupOrder::Forget(id) => {
                self.forget(|memory| memory.forget_note(&id));
            }
            SetupOrder::ForgetAll(kind) => {
                if let Some(scope) = self.scope(kind) {
                    self.forget(|memory| memory.clear_scope(scope));
                }
            }
            SetupOrder::RestoreNotes => self.restore_notes(),
            SetupOrder::ClearHistory => {
                let cleared = self.parts.memory.clear_action_log();
                self.list_history();
                if let Err(error) = cleared {
                    self.view.history_problem = Some(error.to_string());
                }
            }
            _ => unreachable!("`Setup::obey` sends only what is handled here"),
        }
    }

    fn scope(&self, kind: NoteKind) -> Option<MemoryScope> {
        match kind {
            NoteKind::Preference => Some(MemoryScope::Preference),
            NoteKind::General => Some(MemoryScope::Global),
            NoteKind::Routine => Some(MemoryScope::Routine),
            NoteKind::Word => Some(MemoryScope::Vocabulary),
            NoteKind::Task => {
                let latest = || Some(self.parts.memory.recent_tasks(1).ok()?.first()?.id);
                (self.parts.current_task)().or_else(latest).map(MemoryScope::Task)
            }
        }
    }

    /// Deletes notes, and keeps all that went away until the user leaves the page.
    fn forget(&mut self, delete: impl FnOnce(&MemoryStore) -> Result<(), MemoryError>) {
        // The assistant may have added some since.
        self.list_notes();
        let before = self.view.notes.clone();
        let deleted = delete(&self.parts.memory).map_err(|error| error.to_string());
        self.noted(deleted);
        let is_gone = |note: &Note| !self.view.notes.iter().any(|kept| kept.id == note.id);
        let gone: Vec<_> = before.into_iter().filter(is_gone).collect();
        self.view.forgotten.splice(..0, gone);
    }

    fn restore_notes(&mut self) {
        self.list_notes();
        let mut restored = Ok(());
        // They are listed newest first, and each becomes the newest again.
        while let Some(note) = self.view.forgotten.last() {
            // One written under the same name since then is what the user wants now.
            let word = Word::read(note);
            let is_same_word = |kept: &Note| word.as_ref().zip(Word::read(kept)).is_some_and(|(word, kept)| word.is_same(&kept));
            let is_replaced =
                self.view.notes.iter().any(|kept| (kept.scope == note.scope && kept.key == note.key) || is_same_word(kept));
            if !is_replaced {
                restored = self.parts.memory.upsert_note(note.scope, &note.key, &note.content).map_err(|error| error.to_string());
            }
            if restored.is_err() {
                break;
            }
            self.view.forgotten.pop();
        }
        self.noted(restored);
    }

    fn noted(&mut self, result: Result<(), String>) {
        self.view.note_problem = result.err();
        self.list_notes();
    }

    /// Reads the history while its page is open.
    pub(super) fn list_history(&mut self) {
        let is_open = self.page == Some(Page::History);
        let listed = if is_open { self.parts.memory.action_log() } else { Ok(Vec::new()) };
        self.view.history_problem = listed.as_ref().err().map(ToString::to_string);
        self.view.history = listed.unwrap_or_default();
    }

    pub(super) fn list_notes(&mut self) {
        let scopes: Vec<_> = NoteKind::ALL.into_iter().filter_map(|kind| self.scope(kind)).collect();
        let notes: Result<Vec<_>, _> = scopes.into_iter().map(|scope| self.parts.memory.notes(Some(scope))).collect();
        match notes {
            Ok(notes) => self.view.notes = notes.concat(),
            Err(error) => self.view.note_problem = Some(error.to_string()),
        }
    }
}
