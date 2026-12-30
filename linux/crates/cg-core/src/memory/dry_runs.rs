//! How the actions of saved routines compare with what the model did, each time a routine ran. `skyplane-desktop dry-run`
//! shows it, and the model is never told of it.

use super::action_log::short;
use super::{MemoryStore, Result, collect};
use crate::clock::unix_seconds;
use rusqlite::{Row, params};

/// Older runs are deleted.
const KEPT_RUNS: i64 = 1_000;

pub(super) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS dry_runs (
        run INTEGER NOT NULL,
        at REAL NOT NULL,
        routine TEXT NOT NULL,
        step INTEGER NOT NULL,
        action INTEGER NOT NULL,
        replay TEXT NOT NULL,
        verdict TEXT NOT NULL,
        detail TEXT NOT NULL,
        PRIMARY KEY (run, step, action)
    );
";

/// One time that a routine ran.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DryRun {
    pub routine: String,
    /// Such as "2026-12-30 14:05", where the user is.
    pub at: String,
    pub compared: Vec<Compared>,
}

/// One recorded action, or the end of a step, next to what the model did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Compared {
    /// The step of the routine, from 1.
    pub step: usize,
    /// The recorded action of that step, from 1. One more than there are for [`Verdict::More`].
    pub action: usize,
    /// What is recorded, in words.
    pub replay: String,
    pub verdict: Verdict,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Replay would have done what the model did.
    Same,
    /// Replay would have acted, and the model did something else.
    Different { model: String },
    /// Nothing more is recorded for the step, and the model went on. Replay would have left it unfinished.
    More { model: String },
    /// The control is not on the screen.
    NotFound,
    /// Replay would have asked the model, because of this rule.
    Left { rule: String },
}

impl Verdict {
    fn columns(&self) -> (&'static str, &str) {
        match self {
            Self::Same => ("same", ""),
            Self::Different { model } => ("different", model),
            Self::More { model } => ("more", model),
            Self::NotFound => ("not found", ""),
            Self::Left { rule } => ("left", rule),
        }
    }
}

impl MemoryStore {
    /// Adds a run of `routine`. What looks like a secret is left out of it.
    pub fn log_dry_run(&self, routine: &str, compared: &[Compared]) -> Result<()> {
        let mut db = self.db();
        let write = db.transaction()?;
        let run: i64 = write.query_row("SELECT coalesce(max(run), 0) + 1 FROM dry_runs", [], |row| row.get(0))?;
        let now = unix_seconds();
        for Compared { step, action, replay, verdict } in compared {
            let (verdict, detail) = verdict.columns();
            write.execute(
                "INSERT INTO dry_runs(run, at, routine, step, action, replay, verdict, detail)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![run, now, routine, *step as i64, *action as i64, short(replay), verdict, short(detail)],
            )?;
        }
        write.execute("DELETE FROM dry_runs WHERE run <= ?1", [run - KEPT_RUNS])?;
        Ok(write.commit()?)
    }

    /// All runs, the earliest first.
    pub fn dry_runs(&self) -> Result<Vec<DryRun>> {
        let sql = "
            SELECT run, routine, strftime('%Y-%m-%d %H:%M', at, 'unixepoch', 'localtime'), step, action, replay, verdict, detail
            FROM dry_runs ORDER BY run, step, action";
        let rows: Vec<(i64, DryRun)> = collect(&self.db(), sql, [], read)?;
        let runs = rows.chunk_by(|(one, _), (next, _)| one == next).map(|rows| {
            let compared = rows.iter().flat_map(|(_, row)| row.compared.clone()).collect();
            DryRun { compared, ..rows[0].1.clone() }
        });
        Ok(runs.collect())
    }
}

/// A run with only the action of this row.
fn read(row: &Row<'_>) -> rusqlite::Result<(i64, DryRun)> {
    let detail = row.get(7)?;
    let verdict = match row.get_ref(6)?.as_str()? {
        "same" => Verdict::Same,
        "different" => Verdict::Different { model: detail },
        "more" => Verdict::More { model: detail },
        "not found" => Verdict::NotFound,
        _ => Verdict::Left { rule: detail },
    };
    let number = |column| Ok::<_, rusqlite::Error>(row.get::<_, i64>(column)? as usize);
    let compared = Compared { step: number(3)?, action: number(4)?, replay: row.get(5)?, verdict };
    Ok((row.get(0)?, DryRun { routine: row.get(1)?, at: row.get(2)?, compared: vec![compared] }))
}
