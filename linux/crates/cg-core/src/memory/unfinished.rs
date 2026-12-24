//! Instructions that were cut off, and how far each had got. They are written down while the work goes on, so
//! they also outlast a crash.

use super::{MemoryStore, Result, likely_secret, secret_free};
use crate::text::collapse_spaces;
use rusqlite::{OptionalExtension, Row, params};

pub(super) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS unfinished (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        task_id INTEGER NOT NULL,
        instruction TEXT NOT NULL,
        steps TEXT NOT NULL DEFAULT '',
        forgotten INTEGER NOT NULL DEFAULT 0,
        reason TEXT
    );
";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unfinished {
    pub id: i64,
    pub task_id: i64,
    pub instruction: String,
    /// What was done, one line each, oldest first.
    pub steps: Vec<String>,
    /// How many steps before those are not listed any more.
    pub forgotten: usize,
    /// Why it ended. `None` while it goes on, or if Skyplane itself ended in the middle of it.
    pub reason: Option<String>,
}

impl MemoryStore {
    /// Writes down an instruction that is about to be carried out. One that looks like a secret is refused.
    pub fn begin_work(&self, task_id: i64, instruction: &str) -> Result<Unfinished> {
        secret_free(instruction)?;
        let db = self.db();
        db.execute("INSERT INTO unfinished(task_id, instruction) VALUES(?1, ?2)", params![task_id, instruction])?;
        let id = db.last_insert_rowid();
        Ok(Unfinished { id, task_id, instruction: instruction.into(), steps: Vec::new(), forgotten: 0, reason: None })
    }

    /// Writes down how far it got. Once it has a reason, it takes the place of what was cut off before it.
    pub fn save_work(&self, work: &Unfinished) -> Result<()> {
        let steps = work.steps.iter().map(|step| line(step)).collect::<Vec<_>>().join("\n");
        let reason = work.reason.as_deref().map(line);
        let mut db = self.db();
        let write = db.transaction()?;
        write.execute(
            "UPDATE unfinished SET instruction = ?1, steps = ?2, forgotten = ?3, reason = ?4 WHERE id = ?5",
            params![work.instruction, steps, work.forgotten, reason, work.id],
        )?;
        if work.reason.is_some() {
            write.execute("DELETE FROM unfinished WHERE task_id = ?1 AND id < ?2", params![work.task_id, work.id])?;
        }
        Ok(write.commit()?)
    }

    /// It is done, or no longer wanted. So is an earlier attempt at the same instruction.
    pub fn end_work(&self, work: &Unfinished) -> Result<()> {
        self.db().execute(
            "DELETE FROM unfinished WHERE id = ?1 OR (task_id = ?2 AND id < ?1 AND instruction = ?3)",
            params![work.id, work.task_id, work.instruction],
        )?;
        Ok(())
    }

    /// What was cut off last in a task.
    pub fn unfinished(&self, task_id: i64) -> Result<Option<Unfinished>> {
        let sql = "SELECT id, task_id, instruction, steps, forgotten, reason FROM unfinished WHERE task_id = ?1 ORDER BY id DESC LIMIT 1";
        Ok(self.db().query_row(sql, [task_id], read).optional()?)
    }
}

/// `text` as it may be written down. A step with a secret in it was done all the same, so something stays.
fn line(text: &str) -> String {
    match likely_secret(text) {
        Some(kind) => format!("not shown, because it has {kind} in it"),
        None => collapse_spaces(text),
    }
}

fn read(row: &Row<'_>) -> rusqlite::Result<Unfinished> {
    let steps: String = row.get(3)?;
    Ok(Unfinished {
        id: row.get(0)?,
        task_id: row.get(1)?,
        instruction: row.get(2)?,
        steps: steps.lines().map(str::to_owned).collect(),
        forgotten: row.get(4)?,
        reason: row.get(5)?,
    })
}
