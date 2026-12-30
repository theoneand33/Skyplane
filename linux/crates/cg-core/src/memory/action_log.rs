//! What Skyplane heard and what it did, for the user to read. The model is never told of it.

use super::{MemoryStore, Result, collect, without_secret};
use crate::clock::unix_seconds;
use crate::secrets;
use rusqlite::{Row, params};

/// Older entries are deleted.
const KEPT: i64 = 500;
/// The most of one text that is kept.
const MAX_CHARS: usize = 400;

pub(super) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS action_log (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        at REAL NOT NULL,
        kind TEXT NOT NULL,
        text TEXT NOT NULL,
        app TEXT NOT NULL,
        problem TEXT
    );
";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogKind {
    /// The user said it.
    Heard,
    /// The user typed it into Skyplane.
    Asked,
    /// Skyplane did it, or tried to.
    Action,
}

impl LogKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Heard => "heard",
            Self::Asked => "asked",
            Self::Action => "action",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogEntry {
    pub id: i64,
    pub kind: LogKind,
    pub text: String,
    /// The application it happened in. Empty if there is none to name.
    pub app: String,
    /// Why an action was not done, or not as a whole.
    pub problem: Option<String>,
    /// "Today", "Yesterday" or a date such as "2026-12-24", where the user is.
    pub day: String,
    /// Such as "14:05".
    pub time: String,
}

impl MemoryStore {
    /// Adds an entry. What looks like a secret is left out of it.
    pub fn log(&self, kind: LogKind, text: &str, app: &str, problem: Option<&str>) -> Result<()> {
        let mut db = self.db();
        let write = db.transaction()?;
        write.execute(
            "INSERT INTO action_log(at, kind, text, app, problem) VALUES(?1, ?2, ?3, ?4, ?5)",
            params![unix_seconds(), kind.as_str(), short(text), short(app), problem.map(short)],
        )?;
        write.execute("DELETE FROM action_log WHERE id <= ?1", [write.last_insert_rowid() - KEPT])?;
        Ok(write.commit()?)
    }

    /// All entries, the latest first.
    pub fn action_log(&self) -> Result<Vec<LogEntry>> {
        let sql = "
            SELECT id, kind, text, app, problem,
                CASE date(at, 'unixepoch', 'localtime')
                    WHEN date('now', 'localtime') THEN 'Today'
                    WHEN date('now', 'localtime', '-1 day') THEN 'Yesterday'
                    ELSE date(at, 'unixepoch', 'localtime')
                END,
                strftime('%H:%M', at, 'unixepoch', 'localtime')
            FROM action_log ORDER BY id DESC";
        collect(&self.db(), sql, [], read)
    }

    /// Also deletes what is known of routines that ran.
    pub fn clear_action_log(&self) -> Result<()> {
        // Until the checkpoint the texts are still in the file of the latest changes.
        Ok(self.db().execute_batch("DELETE FROM action_log; DELETE FROM dry_runs; PRAGMA wal_checkpoint(TRUNCATE);")?)
    }
}

pub(super) fn short(text: &str) -> String {
    if secrets::names_key_file(text) {
        return "not shown, because it names a file with keys".into();
    }
    let text = without_secret(text);
    match text.char_indices().nth(MAX_CHARS) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text,
    }
}

fn read(row: &Row<'_>) -> rusqlite::Result<LogEntry> {
    let kind = match row.get_ref(1)?.as_str()? {
        "heard" => LogKind::Heard,
        "asked" => LogKind::Asked,
        _ => LogKind::Action,
    };
    Ok(LogEntry {
        id: row.get(0)?,
        kind,
        text: row.get(2)?,
        app: row.get(3)?,
        problem: row.get(4)?,
        day: row.get(5)?,
        time: row.get(6)?,
    })
}
