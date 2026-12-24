//! What Skyplane remembers between sessions, in one SQLite file.
//!
//! It holds preferences, notes, routines and the user's own words, one record per task, how far an instruction got
//! that was cut off, the text of past conversations, and what was heard and done, for the user to read. It never
//! holds screenshots, and refuses text that looks like a key or a token. Every note can be listed, searched and
//! forgotten.

mod action_log;
mod unfinished;

pub use action_log::{LogEntry, LogKind};
pub use unfinished::Unfinished;

use crate::clock::unix_seconds;
use crate::models::{ConversationMessage, new_id};
use crate::private_files;
use crate::text::{collapse_spaces, pattern};
use rusqlite::{Connection, OptionalExtension, Row, params};
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryScope {
    Preference,
    Global,
    /// One [`Routine`](crate::routines::Routine) per note. The model is told of them apart from the notes.
    Routine,
    /// One [`Word`](crate::vocabulary::Word) per note. The model is told of them apart from the notes.
    Vocabulary,
    Task(i64),
}

impl MemoryScope {
    pub fn kind(self) -> &'static str {
        match self {
            Self::Preference => "preference",
            Self::Global => "global",
            Self::Routine => "routine",
            Self::Vocabulary => "vocabulary",
            Self::Task(_) => "task",
        }
    }

    /// Tasks start at 1; 0 marks what belongs to none.
    fn task_id(self) -> i64 {
        if let Self::Task(id) = self { id } else { 0 }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    pub id: String,
    pub scope: MemoryScope,
    pub key: String,
    pub content: String,
    pub updated_at: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskState {
    Active,
    Paused,
    Interrupted,
    Completed,
}

impl TaskState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Paused => "paused",
            Self::Interrupted => "interrupted",
            Self::Completed => "completed",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TaskRecord {
    pub id: i64,
    pub title: String,
    pub state: TaskState,
    pub summary: String,
    pub updated_at: f64,
}

#[derive(Debug, thiserror::Error)]
pub enum MemoryError {
    #[error("Could not open the memory database: {0}")]
    Open(String),
    #[error("SQLite error: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("Not remembered, because it looks like a secret: {0}")]
    SecretRejected(&'static str),
}

type Result<T> = std::result::Result<T, MemoryError>;

/// Every call is one short query, so the store may be used from async code directly.
#[derive(Debug)]
pub struct MemoryStore(Mutex<Connection>);

const SCHEMA: &str = "
    PRAGMA busy_timeout = 2000;
    PRAGMA journal_mode = WAL;
    PRAGMA secure_delete = ON;

    CREATE TABLE IF NOT EXISTS tasks (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        title TEXT NOT NULL,
        state TEXT NOT NULL,
        last_summary TEXT NOT NULL DEFAULT '',
        created_at REAL NOT NULL,
        updated_at REAL NOT NULL
    );

    CREATE TABLE IF NOT EXISTS note_files (
        id TEXT PRIMARY KEY NOT NULL,
        task_id INTEGER NOT NULL,
        scope_kind TEXT NOT NULL,
        key_path TEXT NOT NULL,
        content TEXT NOT NULL,
        created_at REAL NOT NULL,
        updated_at REAL NOT NULL,
        UNIQUE(task_id, scope_kind, key_path)
    );
    CREATE INDEX IF NOT EXISTS idx_note_files_scope ON note_files(task_id, scope_kind, updated_at DESC);

    CREATE TABLE IF NOT EXISTS history_entries (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        task_id INTEGER NOT NULL,
        role TEXT NOT NULL,
        text TEXT NOT NULL,
        created_at REAL NOT NULL
    );
    CREATE INDEX IF NOT EXISTS idx_history_task ON history_entries(task_id, id DESC);

    CREATE VIRTUAL TABLE IF NOT EXISTS note_search USING fts5(record_id UNINDEXED, key_path, content);
";
const NOTE: &str = "n.id, n.task_id, n.scope_kind, n.key_path, n.content, n.updated_at";
const TASK: &str = "id, title, state, last_summary, updated_at";
/// Notes of one kind given to the model.
const NOTES_IN_CONTEXT: usize = 12;
const RELATED_IN_CONTEXT: usize = 5;

impl MemoryStore {
    /// Opens or creates the database. The folder and the file are readable by the user only.
    pub fn open(path: &Path) -> Result<Self> {
        let failed = |e: std::io::Error| MemoryError::Open(e.to_string());
        if let Some(folder) = path.parent() {
            private_files::create_folder(folder).map_err(failed)?;
        }
        private_files::create_file(path).map_err(failed)?;
        Self::start(Connection::open(path))
    }

    /// A store that is gone when it is dropped.
    pub fn in_memory() -> Result<Self> {
        Self::start(Connection::open_in_memory())
    }

    fn start(connection: rusqlite::Result<Connection>) -> Result<Self> {
        let connection = connection.map_err(|e| MemoryError::Open(e.to_string()))?;
        connection.execute_batch(SCHEMA)?;
        connection.execute_batch(unfinished::SCHEMA)?;
        connection.execute_batch(action_log::SCHEMA)?;
        Ok(Self(Mutex::new(connection)))
    }

    fn db(&self) -> MutexGuard<'_, Connection> {
        // Each write is one transaction, so a panic elsewhere leaves the connection usable.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    // Tasks

    pub fn create_task(&self, title: &str, state: TaskState, summary: &str) -> Result<TaskRecord> {
        let now = unix_seconds();
        let db = self.db();
        db.execute(
            "INSERT INTO tasks(title, state, last_summary, created_at, updated_at) VALUES(?1, ?2, ?3, ?4, ?4)",
            params![title, state.as_str(), summary, now],
        )?;
        Ok(TaskRecord { id: db.last_insert_rowid(), title: title.into(), state, summary: summary.into(), updated_at: now })
    }

    /// Changes the given fields of a task; `None` keeps a field.
    pub fn update_task(&self, id: i64, title: Option<&str>, state: Option<TaskState>, summary: Option<&str>) -> Result<()> {
        self.db().execute(
            "UPDATE tasks SET title = coalesce(?1, title), state = coalesce(?2, state),
             last_summary = coalesce(?3, last_summary), updated_at = ?4 WHERE id = ?5",
            params![title, state.map(TaskState::as_str), summary, unix_seconds(), id],
        )?;
        Ok(())
    }

    pub fn task(&self, id: i64) -> Result<Option<TaskRecord>> {
        let sql = format!("SELECT {TASK} FROM tasks WHERE id = ?1");
        Ok(self.db().query_row(&sql, [id], read_task).optional()?)
    }

    /// The most recent task that is not finished.
    pub fn latest_resumable_task(&self) -> Result<Option<TaskRecord>> {
        let sql = format!("SELECT {TASK} FROM tasks WHERE state != 'completed' ORDER BY updated_at DESC LIMIT 1");
        Ok(self.db().query_row(&sql, [], read_task).optional()?)
    }

    /// The latest tasks, most recently changed first.
    pub fn recent_tasks(&self, limit: usize) -> Result<Vec<TaskRecord>> {
        let sql = format!("SELECT {TASK} FROM tasks ORDER BY updated_at DESC LIMIT ?1");
        collect(&self.db(), &sql, [limit as i64], read_task)
    }

    // Notes

    /// Saves a note under `key`, replacing the one already there.
    pub fn upsert_note(&self, scope: MemoryScope, key: &str, content: &str) -> Result<()> {
        let (key, content) = (key.trim(), content.trim());
        secret_free(content)?;
        secret_free(key)?;
        let mut db = self.db();
        let write = db.transaction()?;
        let id: String = write.query_row(
            "INSERT INTO note_files(id, task_id, scope_kind, key_path, content, created_at, updated_at)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?6)
             ON CONFLICT(task_id, scope_kind, key_path) DO UPDATE SET
                 content = excluded.content, updated_at = excluded.updated_at
             RETURNING id",
            params![new_id(), scope.task_id(), scope.kind(), key, content, unix_seconds()],
            |row| row.get(0),
        )?;
        write.execute("DELETE FROM note_search WHERE record_id = ?1", [&id])?;
        write.execute("INSERT INTO note_search(record_id, key_path, content) VALUES(?1, ?2, ?3)", params![id, key, content])?;
        Ok(write.commit()?)
    }

    /// The notes of one scope, or all of them, newest first.
    pub fn notes(&self, scope: Option<MemoryScope>) -> Result<Vec<Note>> {
        let sql = format!(
            "SELECT {NOTE} FROM note_files n WHERE ?1 IS NULL OR (n.task_id = ?1 AND n.scope_kind = ?2) ORDER BY n.updated_at DESC"
        );
        collect(&self.db(), &sql, params![scope.map(MemoryScope::task_id), scope.map(MemoryScope::kind)], read_note)
    }

    /// Notes holding a word that starts with any word of `query`, best match first. Routines and words are left out.
    pub fn search_notes(&self, query: &str, limit: usize) -> Result<Vec<Note>> {
        // Quoting makes each word literal: it cannot be an FTS5 operator.
        let words: Vec<_> =
            query.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(|w| format!("\"{w}\"*")).collect();
        if words.is_empty() {
            return Ok(Vec::new());
        }
        let sql = format!(
            "SELECT {NOTE} FROM note_search JOIN note_files n ON n.id = record_id
             WHERE note_search MATCH ?1 AND n.scope_kind NOT IN ('routine', 'vocabulary') ORDER BY bm25(note_search) LIMIT ?2"
        );
        collect(&self.db(), &sql, params![words.join(" OR "), limit as i64], read_note)
    }

    pub fn forget_note(&self, id: &str) -> Result<()> {
        let mut db = self.db();
        let write = db.transaction()?;
        write.execute("DELETE FROM note_files WHERE id = ?1", [id])?;
        write.execute("DELETE FROM note_search WHERE record_id = ?1", [id])?;
        Ok(write.commit()?)
    }

    pub fn clear_scope(&self, scope: MemoryScope) -> Result<()> {
        for note in self.notes(Some(scope))? {
            self.forget_note(&note.id)?;
        }
        Ok(())
    }

    // Conversation

    /// Adds a line to a task's conversation. A line that looks like a secret is stored redacted.
    pub fn append_history(&self, task_id: i64, role: &str, text: &str) -> Result<()> {
        let text = if likely_secret(text).is_some() { "[redacted sensitive content]" } else { text };
        self.db().execute(
            "INSERT INTO history_entries(task_id, role, text, created_at) VALUES(?1, ?2, ?3, ?4)",
            params![task_id, role, text, unix_seconds()],
        )?;
        Ok(())
    }

    /// The last `limit` lines of a task's conversation, oldest first.
    pub fn recent_history(&self, task_id: i64, limit: usize) -> Result<Vec<ConversationMessage>> {
        let sql = "SELECT role, text, created_at FROM history_entries WHERE task_id = ?1 ORDER BY id DESC LIMIT ?2";
        let read = |row: &Row| Ok(ConversationMessage { role: row.get(0)?, text: row.get(1)?, timestamp: row.get(2)? });
        let mut lines = collect(&self.db(), sql, params![task_id, limit as i64], read)?;
        lines.reverse();
        Ok(lines)
    }

    /// The notes the model gets with a turn: preferences, global notes, this task's notes and any
    /// others that match `query`.
    pub fn render_context(&self, task_id: i64, query: &str) -> Result<String> {
        let mut lines = Vec::new();
        let mut shown = Vec::new();
        for (heading, scope) in [
            ("[User Preferences]", MemoryScope::Preference),
            ("[Persistent Memory]", MemoryScope::Global),
            ("[Current Task Notes & Progress]", MemoryScope::Task(task_id)),
        ] {
            let notes = self.notes(Some(scope))?;
            if !notes.is_empty() {
                lines.push(heading.to_owned());
                lines.extend(notes.iter().take(NOTES_IN_CONTEXT).map(|n| format!("- {}: {}", n.key, n.content)));
            }
            shown.extend(notes.into_iter().map(|n| n.id));
        }
        let mut related = self.search_notes(query, RELATED_IN_CONTEXT)?;
        related.retain(|n| !shown.contains(&n.id));
        if !related.is_empty() {
            lines.push("[Related Prior Notes]".to_owned());
            lines.extend(related.iter().map(|n| format!("- ({}) {}: {}", n.scope.kind(), n.key, n.content)));
        }
        Ok(lines.join("\n"))
    }
}

fn collect<T>(
    db: &Connection,
    sql: &str,
    params: impl rusqlite::Params,
    read: impl FnMut(&Row<'_>) -> rusqlite::Result<T>,
) -> Result<Vec<T>> {
    Ok(db.prepare(sql)?.query_map(params, read)?.collect::<rusqlite::Result<_>>()?)
}

fn read_note(row: &Row<'_>) -> rusqlite::Result<Note> {
    let scope = match row.get_ref(2)?.as_str()? {
        "preference" => MemoryScope::Preference,
        "global" => MemoryScope::Global,
        "routine" => MemoryScope::Routine,
        "vocabulary" => MemoryScope::Vocabulary,
        _ => MemoryScope::Task(row.get(1)?),
    };
    Ok(Note { id: row.get(0)?, scope, key: row.get(3)?, content: row.get(4)?, updated_at: row.get(5)? })
}

fn read_task(row: &Row<'_>) -> rusqlite::Result<TaskRecord> {
    let state = match row.get_ref(2)?.as_str()? {
        "paused" => TaskState::Paused,
        "interrupted" => TaskState::Interrupted,
        "completed" => TaskState::Completed,
        _ => TaskState::Active,
    };
    Ok(TaskRecord { id: row.get(0)?, title: row.get(1)?, state, summary: row.get(3)?, updated_at: row.get(4)? })
}

fn secret_free(text: &str) -> Result<()> {
    likely_secret(text).map_or(Ok(()), |kind| Err(MemoryError::SecretRejected(kind)))
}

/// `text` on one line, as it may be written down. If there is a secret in it, something still tells that it was there.
fn without_secret(text: &str) -> String {
    match likely_secret(text) {
        Some(kind) => format!("not shown, because it has {kind} in it"),
        None => collapse_spaces(text),
    }
}

/// What kind of key or token `text` seems to hold.
pub fn likely_secret(text: &str) -> Option<&'static str> {
    let kinds = [
        (pattern!("sk-[A-Za-z0-9_-]{20,}"), "an API key"),
        (pattern!("ghp_[A-Za-z0-9]{20,}"), "a GitHub token"),
        (pattern!("AIza[0-9A-Za-z_-]{30,}"), "a Google API key"),
        (pattern!("-----BEGIN [A-Z ]*PRIVATE KEY-----"), "a private key"),
    ];
    kinds.into_iter().find(|(pattern, _)| pattern.is_match(text)).map(|(_, kind)| kind)
}
