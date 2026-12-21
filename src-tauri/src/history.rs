//! Local query history (ADR-0018): every statement sent to `execute_query`, in a SQLite file in the
//! app data folder. A convenience, not a safety layer: a failure to record never blocks a query.
//!
//! Staging and production statements (and secret-bearing ones anywhere) are stored masked
//! ([`crate::redact::mask`]). If that cannot be done with certainty, the text is withheld and only
//! the metadata is kept.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rusqlite::{OptionalExtension, params};
use serde::Serialize;

use crate::classifier::StatementKind;
use crate::db::QueryResult;
use crate::domain::{Connection, Engine, Environment};
use crate::driver;
use crate::error::{AppError, AppResult};

const FILE_NAME: &str = "history.db";
/// Oldest entries beyond this are deleted.
pub const MAX_ENTRIES: i64 = 10_000;
const MAX_SQL_CHARS: usize = 20_000;
const MAX_ERROR_CHARS: usize = 2_000;
pub const DEFAULT_PAGE: u32 = 200;
const MAX_PAGE: u32 = 1_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Outcome {
    Ok,
    Error,
    /// Refused by a safety layer before it ran (read-only, volatile function, missing confirmation).
    Blocked,
    Cancelled,
}

impl Outcome {
    fn as_str(self) -> &'static str {
        match self {
            Outcome::Ok => "ok",
            Outcome::Error => "error",
            Outcome::Blocked => "blocked",
            Outcome::Cancelled => "cancelled",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub id: i64,
    /// RFC 3339, UTC, of the latest run.
    pub at: String,
    pub connection_id: String,
    /// Name and environment when it ran; the connection may have changed or been deleted since.
    pub connection_name: String,
    pub env: String,
    pub database: String,
    /// `None`: withheld, because it could not be masked safely.
    pub sql: Option<String>,
    pub masked: bool,
    pub truncated: bool,
    pub kind: Option<String>,
    pub outcome: String,
    pub error_code: Option<String>,
    pub sqlstate: Option<String>,
    /// Only for unmasked entries: server messages can quote data.
    pub error: Option<String>,
    pub rows: Option<i64>,
    pub duration_ms: Option<i64>,
    /// Consecutive identical runs are folded into one entry (e.g. "fetch more").
    pub runs: i64,
    /// `console`, `mcp` for queries the MCP server ran (ADR-0034), or `ask` for the ones the Ask
    /// panel's model ran (ADR-0035).
    pub source: String,
}

pub struct History {
    path: PathBuf,
    db: Mutex<Option<rusqlite::Connection>>,
    source: &'static str,
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS query_history (
    id INTEGER PRIMARY KEY,
    at TEXT NOT NULL,
    connection_id TEXT NOT NULL,
    connection_name TEXT NOT NULL,
    env TEXT NOT NULL,
    database TEXT NOT NULL,
    sql TEXT,
    masked INTEGER NOT NULL,
    truncated INTEGER NOT NULL,
    kind TEXT,
    outcome TEXT NOT NULL,
    error_code TEXT,
    sqlstate TEXT,
    error TEXT,
    rows INTEGER,
    duration_ms INTEGER,
    runs INTEGER NOT NULL DEFAULT 1
);
CREATE INDEX IF NOT EXISTS query_history_connection ON query_history (connection_id, id);
CREATE TABLE IF NOT EXISTS saved_queries (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    folder TEXT NOT NULL DEFAULT '',
    description TEXT,
    sql TEXT NOT NULL,
    kind TEXT,
    connection_id TEXT,
    created TEXT NOT NULL,
    updated TEXT NOT NULL
);
PRAGMA user_version = 2;
";

/// The engine's own masking: a statement is only masked by the parser that would run it.
fn mask(engine: Engine, sql: &str) -> Option<String> {
    driver::mask(engine, sql)
}

/// Whether statements on this connection are stored masked.
fn masks(conn: &Connection, sql: &str) -> bool {
    matches!(conn.env, Environment::Staging | Environment::Prod)
        // Unparseable SQL counts as sensitive: it cannot be checked.
        || driver::classify(conn.engine, sql).map_or(true, |s| s.iter().any(|s| s.sensitive))
}

fn kind_name(kind: StatementKind) -> Option<String> {
    serde_json::to_value(kind)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
}

fn outcome_of(e: &AppError) -> Option<Outcome> {
    Some(match e {
        // Nothing ran; the frontend reconnects and sends it again, or there was nothing to send.
        AppError::NotConnected | AppError::EmptyQuery => return None,
        AppError::Cancelled => Outcome::Cancelled,
        AppError::Db { sqlstate, .. } if sqlstate.as_deref() == Some("57014") => Outcome::Cancelled,
        AppError::ReadOnly(_)
        | AppError::VolatileFunction(_)
        | AppError::UnsafeSession(_)
        | AppError::ConfirmationRequired(_)
        | AppError::Audit(_) => Outcome::Blocked,
        _ => Outcome::Error,
    })
}

fn cut(s: &str, max: usize) -> (String, bool) {
    if s.chars().count() > max {
        (s.chars().take(max).collect(), true)
    } else {
        (s.to_string(), false)
    }
}

impl History {
    pub fn new(dir: &Path) -> Self {
        Self {
            path: dir.join(FILE_NAME),
            db: Mutex::new(None),
            source: "console",
        }
    }

    /// The same file, with every entry marked as run by the MCP server (ADR-0034).
    pub fn for_mcp(dir: &Path) -> Self {
        Self {
            source: "mcp",
            ..Self::new(dir)
        }
    }

    /// The same file, with every entry marked as run for the Ask panel's model (ADR-0035).
    pub fn for_ask(dir: &Path) -> Self {
        Self {
            source: "ask",
            ..Self::new(dir)
        }
    }

    fn with_db<T>(
        &self,
        f: impl FnOnce(&mut rusqlite::Connection) -> AppResult<T>,
    ) -> AppResult<T> {
        let mut guard = self.db.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_none() {
            *guard = Some(self.open()?);
        }
        let result = f(guard.as_mut().expect("opened above"));
        if result.is_err() {
            // Reopen next time; the file may have been removed or replaced.
            *guard = None;
        }
        result
    }

    fn open(&self) -> AppResult<rusqlite::Connection> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // Statements can contain customer data: only the user may read the file. SQLite gives its
        // journal the database file's permissions.
        #[cfg(unix)]
        {
            use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .mode(0o600)
                .open(&self.path)?;
            std::fs::set_permissions(&self.path, std::fs::Permissions::from_mode(0o600))?;
        }
        let db = rusqlite::Connection::open(&self.path)?;
        // Deleted and pruned entries are overwritten, not left in free pages.
        db.execute_batch("PRAGMA secure_delete = ON;")?;
        // The app and the MCP server may write at the same time (ADR-0034).
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        db.execute_batch(SCHEMA)?;
        let has_source: bool = db.query_row(
            "SELECT count(*) > 0 FROM pragma_table_info('query_history') WHERE name = 'source'",
            [],
            |r| r.get(0),
        )?;
        if !has_source {
            match db.execute_batch(
                "ALTER TABLE query_history ADD COLUMN source TEXT NOT NULL DEFAULT 'console'",
            ) {
                // The app and the MCP server opened an old file at the same moment.
                Err(e) if e.to_string().contains("duplicate column") => {}
                other => other?,
            }
        }
        Ok(db)
    }

    /// Records one `execute_query` call. Errors are reported to stderr only.
    pub fn record_quietly(&self, conn: &Connection, sql: &str, result: &AppResult<QueryResult>) {
        if let Err(e) = self.record(conn, sql, result) {
            eprintln!("quarry: could not record query history: {e}");
        }
    }

    /// A statement that ran successfully outside `execute_query` (grid edits), with one row changed.
    pub fn record_applied(&self, conn: &Connection, sql: &str) {
        let statement = match driver::classify(conn.engine, sql) {
            Ok(s) if s.len() == 1 => s.into_iter().next().unwrap(),
            _ => return,
        };
        let result = Ok(QueryResult {
            statement,
            columns: vec![],
            rows: vec![],
            truncated: false,
            rows_affected: Some(1),
            duration_ms: 0,
        });
        self.record_quietly(conn, sql, &result);
    }

    pub fn record(
        &self,
        conn: &Connection,
        sql: &str,
        result: &AppResult<QueryResult>,
    ) -> AppResult<()> {
        let sql = sql.trim().trim_end_matches(';').trim_end();
        if sql.is_empty() {
            return Ok(());
        }
        let outcome = match result {
            Ok(_) => Outcome::Ok,
            Err(e) => match outcome_of(e) {
                Some(o) => o,
                None => return Ok(()),
            },
        };
        let masked = masks(conn, sql);
        let stored = if masked {
            mask(conn.engine, sql)
        } else {
            Some(sql.to_string())
        };
        let (stored, truncated) = match stored {
            Some(s) => {
                let (s, t) = cut(&s, MAX_SQL_CHARS);
                (Some(s), t)
            }
            None => (None, false),
        };
        let kind = match result {
            Ok(r) => kind_name(r.statement.kind),
            Err(_) => driver::classify(conn.engine, sql)
                .ok()
                .and_then(|s| s.first().and_then(|s| kind_name(s.kind))),
        };
        let (error_code, sqlstate, error) = match result {
            Ok(_) => (None, None, None),
            Err(e) => (
                Some(e.code().to_string()),
                match e {
                    AppError::Db { sqlstate, .. } => sqlstate.clone(),
                    _ => None,
                },
                (!masked).then(|| cut(&e.to_string(), MAX_ERROR_CHARS).0),
            ),
        };
        let (rows, duration_ms) = match result {
            Ok(r) => (
                r.rows_affected.map(|n| n as i64),
                Some(r.duration_ms as i64),
            ),
            Err(_) => (None, None),
        };
        let env = serde_json::to_value(conn.env)?
            .as_str()
            .unwrap_or_default()
            .to_string();
        let at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);

        self.with_db(|db| {
            // Immediate: a deferred read-then-write would fail at once (no busy wait) while the other
            // process writes, and the entry would be lost.
            let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            // The same statement again on the same connection updates the newest entry.
            let last: Option<(i64, String, Option<String>, bool, String)> = tx
                .query_row(
                    "SELECT id, connection_id, sql, masked, source FROM query_history
                     ORDER BY id DESC LIMIT 1",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .optional()?;
            let repeat = last.and_then(|(id, c, prev, m, source)| {
                (c == conn.id
                    && m == masked
                    && source == self.source
                    && prev.is_some()
                    && prev == stored)
                    .then_some(id)
            });
            if let Some(id) = repeat {
                tx.execute(
                    "UPDATE query_history SET at = ?1, kind = ?2, outcome = ?3, error_code = ?4,
                         sqlstate = ?5, error = ?6, rows = ?7, duration_ms = ?8, runs = runs + 1
                     WHERE id = ?9",
                    params![
                        at,
                        kind,
                        outcome.as_str(),
                        error_code,
                        sqlstate,
                        error,
                        rows,
                        duration_ms,
                        id
                    ],
                )?;
            } else {
                tx.execute(
                    "INSERT INTO query_history (at, connection_id, connection_name, env, database,
                         sql, masked, truncated, kind, outcome, error_code, sqlstate, error, rows,
                         duration_ms, source)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
                    params![
                        at,
                        conn.id,
                        conn.name,
                        env,
                        conn.database,
                        stored,
                        masked,
                        truncated,
                        kind,
                        outcome.as_str(),
                        error_code,
                        sqlstate,
                        error,
                        rows,
                        duration_ms,
                        self.source
                    ],
                )?;
                tx.execute(
                    "DELETE FROM query_history WHERE id <= (SELECT max(id) FROM query_history) - ?1",
                    [MAX_ENTRIES],
                )?;
            }
            tx.commit()?;
            Ok(())
        })
    }

    /// Masks the clear-text entries of a connection that is now staging or production, so text
    /// recorded while it was labelled local or dev does not stay readable.
    pub fn remask(&self, conn: &Connection) -> AppResult<()> {
        if !matches!(conn.env, Environment::Staging | Environment::Prod) {
            return Ok(());
        }
        self.with_db(|db| {
            // Immediate, like `record`: a deferred read-then-write fails at once while the MCP server writes.
            let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let plain: Vec<(i64, Option<String>)> = {
                let mut stmt = tx.prepare(
                    "SELECT id, sql FROM query_history WHERE connection_id = ?1 AND masked = 0",
                )?;
                stmt.query_map([&conn.id], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<Result<_, _>>()?
            };
            for (id, sql) in plain {
                let masked = sql
                    .as_deref()
                    .and_then(|s| mask(conn.engine, s))
                    .map(|s| cut(&s, MAX_SQL_CHARS).0);
                tx.execute(
                    "UPDATE query_history SET sql = ?1, masked = 1, error = NULL WHERE id = ?2",
                    params![masked, id],
                )?;
            }
            tx.commit()?;
            Ok(())
        })
    }

    /// Newest first. `search` matches statement text and connection name; `before` pages by id.
    pub fn list(
        &self,
        search: Option<&str>,
        connection_id: Option<&str>,
        before: Option<i64>,
        limit: Option<u32>,
    ) -> AppResult<Vec<HistoryEntry>> {
        let limit = limit.unwrap_or(DEFAULT_PAGE).clamp(1, MAX_PAGE);
        let pattern = search.map(str::trim).filter(|s| !s.is_empty()).map(|s| {
            let escaped = s
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_");
            format!("%{escaped}%")
        });
        self.with_db(|db| {
            let mut stmt = db.prepare(
                "SELECT id, at, connection_id, connection_name, env, database, sql, masked,
                        truncated, kind, outcome, error_code, sqlstate, error, rows, duration_ms, runs,
                        source
                 FROM query_history
                 WHERE (?1 IS NULL OR sql LIKE ?1 ESCAPE '\\' OR connection_name LIKE ?1 ESCAPE '\\')
                   AND (?2 IS NULL OR connection_id = ?2)
                   AND (?3 IS NULL OR id < ?3)
                 ORDER BY id DESC
                 LIMIT ?4",
            )?;
            let rows = stmt.query_map(params![pattern, connection_id, before, limit], |r| {
                Ok(HistoryEntry {
                    id: r.get(0)?,
                    at: r.get(1)?,
                    connection_id: r.get(2)?,
                    connection_name: r.get(3)?,
                    env: r.get(4)?,
                    database: r.get(5)?,
                    sql: r.get(6)?,
                    masked: r.get(7)?,
                    truncated: r.get(8)?,
                    kind: r.get(9)?,
                    outcome: r.get(10)?,
                    error_code: r.get(11)?,
                    sqlstate: r.get(12)?,
                    error: r.get(13)?,
                    rows: r.get(14)?,
                    duration_ms: r.get(15)?,
                    runs: r.get(16)?,
                    source: r.get(17)?,
                })
            })?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }

    /// When each connection last ran a query for `source` (`mcp`, `ask`): what the Explorer shows
    /// as AI activity. Display only.
    pub fn last_by_source(&self, source: &str) -> AppResult<Vec<(String, String)>> {
        self.with_db(|db| {
            let mut stmt = db.prepare(
                "SELECT connection_id, max(at) FROM query_history WHERE source = ?1
                 GROUP BY connection_id",
            )?;
            let rows = stmt.query_map(params![source], |r| Ok((r.get(0)?, r.get(1)?)))?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }

    /// Deletes every entry and compacts the file. Old pages may still survive in freed disk blocks
    /// (SQLite's rollback journal is unlinked, not overwritten).
    pub fn clear(&self) -> AppResult<()> {
        self.with_db(|db| {
            db.execute("DELETE FROM query_history", [])?;
            db.execute_batch("VACUUM")?;
            Ok(())
        })
    }

    #[cfg(test)]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

mod saved;
pub use saved::{SavedQuery, SavedQueryInput};

#[cfg(test)]
mod tests;
