//! Append-only audit log of production write access (ADR-0016): one JSON object per line.
//! Never contains secrets. Callers treat a failed write to the log as a reason not to proceed.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Serialize;

use crate::classifier::StatementKind;
use crate::domain::{AiAccess, Connection, Environment};
use crate::error::{AppError, AppResult};

const FILE_NAME: &str = "audit.log";
/// Statements are logged in full up to this size; longer ones are cut (and marked as such).
const MAX_STATEMENT_CHARS: usize = 20_000;

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "event", rename_all = "kebab-case")]
pub enum AuditEvent {
    Unlock {
        minutes: u32,
        reason: String,
    },
    Lock,
    Expired,
    /// Logged before the statement runs; the outcome follows as `WriteResult`.
    Write {
        statement: String,
        kind: StatementKind,
        truncated: bool,
        redacted: bool,
    },
    WriteResult {
        outcome: WriteOutcome,
        rows_affected: Option<u64>,
        error: Option<String>,
    },
    /// What the MCP server may do with the connection changed (ADR-0034).
    AiAccess {
        from: AiAccess,
        to: AiAccess,
    },
    /// The provider the Ask panel sends this connection's schema and rows to was set or changed
    /// (ADR-0035); one entry per connection with AI access. `from` is `None` when no provider was
    /// set up by the app before.
    AiProvider {
        from: Option<String>,
        to: String,
    },
    /// The first use of a provider on a protected connection was confirmed with its name.
    AiProviderConfirmed {
        provider: String,
    },
}

#[derive(Serialize)]
struct Line<'a> {
    at: String,
    connection_id: &'a str,
    connection: &'a str,
    env: Environment,
    host: &'a str,
    port: u16,
    database: &'a str,
    user: &'a str,
    #[serde(flatten)]
    event: &'a AuditEvent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum WriteOutcome {
    Committed,
    /// The server reported an error; nothing was committed.
    Failed,
    /// The connection was lost during COMMIT; the server may or may not have committed.
    Unknown,
}

pub struct AuditLog {
    path: PathBuf,
    file: Mutex<Option<File>>,
}

impl AuditLog {
    pub fn new(dir: &Path) -> Self {
        Self {
            path: dir.join(FILE_NAME),
            file: Mutex::new(None),
        }
    }

    #[cfg(test)]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The newest `limit` events, newest first, for the audit viewer. A line that is not valid JSON
    /// (e.g. cut off by a crash) is returned as `{"event": "unreadable"}` rather than hidden.
    pub fn recent(&self, limit: usize) -> AppResult<Vec<serde_json::Value>> {
        let text = match std::fs::read_to_string(&self.path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
            Err(e) => return Err(e.into()),
        };
        Ok(text
            .lines()
            .rev()
            .filter(|l| !l.trim().is_empty())
            .take(limit)
            .map(|l| {
                serde_json::from_str(l)
                    .unwrap_or_else(|_| serde_json::json!({ "event": "unreadable" }))
            })
            .collect())
    }

    /// Appends one event and flushes it to disk before returning.
    pub fn record(&self, conn: &Connection, event: AuditEvent) -> AppResult<()> {
        let line = Line {
            at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            connection_id: &conn.id,
            connection: &conn.name,
            env: conn.env,
            host: &conn.host,
            port: conn.port,
            database: &conn.database,
            user: &conn.user,
            event: &event,
        };
        let mut text = serde_json::to_string(&line)?;
        text.push('\n');
        let mut guard = self.file.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_none() {
            if let Some(dir) = self.path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let mut options = OpenOptions::new();
            options.create(true).append(true);
            // Statements can contain customer data: only the user may read the log.
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            *guard = Some(options.open(&self.path)?);
        }
        let file = guard.as_mut().expect("opened above");
        let written = file
            .write_all(text.as_bytes())
            .and_then(|()| file.sync_data());
        if let Err(e) = written {
            // Reopen next time; the handle may be broken (disk full, file removed).
            *guard = None;
            return Err(AppError::Audit(e.to_string()));
        }
        Ok(())
    }
}

impl AuditEvent {
    /// `sensitive` statements (role passwords, user mappings, servers, subscriptions) are stored with
    /// every literal replaced by a placeholder, so no secret reaches the disk.
    pub fn write(statement: &str, kind: StatementKind, sensitive: bool) -> Self {
        let statement = if sensitive {
            crate::redact::mask(statement).unwrap_or_else(|| "<statement withheld>".into())
        } else {
            statement.to_string()
        };
        let truncated = statement.chars().count() > MAX_STATEMENT_CHARS;
        let statement = if truncated {
            statement.chars().take(MAX_STATEMENT_CHARS).collect()
        } else {
            statement
        };
        AuditEvent::Write {
            statement,
            kind,
            truncated,
            redacted: sensitive,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn conn() -> Connection {
        Connection {
            id: "c1".into(),
            name: "payments".into(),
            group: "g".into(),
            engine: Default::default(),
            env: Environment::Prod,
            host: "db.internal".into(),
            port: 5432,
            database: "pay".into(),
            user: "kamil".into(),
            read_only: false,
            ca_cert: None,
            ai_access: Default::default(),
            proxy: None,
        }
    }

    #[test]
    fn appends_one_json_object_per_line() {
        let dir = std::env::temp_dir().join(format!("quarry-audit-{}", std::process::id()));
        let log = AuditLog::new(&dir);
        log.record(
            &conn(),
            AuditEvent::Unlock {
                minutes: 10,
                reason: "INC-1 fix totals".into(),
            },
        )
        .unwrap();
        log.record(
            &conn(),
            AuditEvent::write(
                "UPDATE t SET a = 1 WHERE id = 2",
                StatementKind::Write,
                false,
            ),
        )
        .unwrap();
        log.record(
            &conn(),
            AuditEvent::WriteResult {
                outcome: WriteOutcome::Committed,
                rows_affected: Some(1),
                error: None,
            },
        )
        .unwrap();
        log.record(&conn(), AuditEvent::Lock).unwrap();
        let text = std::fs::read_to_string(log.path()).unwrap();
        let lines: Vec<serde_json::Value> = text
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        let events: Vec<_> = lines.iter().map(|l| l["event"].as_str().unwrap()).collect();
        assert_eq!(events, ["unlock", "write", "write-result", "lock"]);
        assert_eq!(lines[0]["reason"], "INC-1 fix totals");
        assert_eq!(lines[0]["minutes"], 10);
        assert_eq!(
            (&lines[0]["env"], &lines[0]["database"], &lines[0]["host"]),
            (&json!("prod"), &json!("pay"), &json!("db.internal"))
        );
        assert_eq!(lines[1]["kind"], "write");
        assert_eq!(lines[2]["rows_affected"], 1);
        assert_eq!(lines[2]["outcome"], "committed");
        assert!(
            lines
                .iter()
                .all(|l| l["at"].as_str().unwrap().ends_with('Z'))
        );
        // Appending, not overwriting.
        log.record(&conn(), AuditEvent::Expired).unwrap();
        assert_eq!(
            std::fs::read_to_string(log.path()).unwrap().lines().count(),
            5
        );
        // The viewer reads newest first and shows broken lines instead of skipping them.
        std::fs::OpenOptions::new()
            .append(true)
            .open(log.path())
            .unwrap()
            .write_all(b"{\"at\": \"cut off\n")
            .unwrap();
        let recent = log.recent(3).unwrap();
        let events: Vec<_> = recent
            .iter()
            .map(|l| l["event"].as_str().unwrap())
            .collect();
        assert_eq!(events, ["unreadable", "expired", "lock"]);
        assert!(
            AuditLog::new(&dir.join("missing"))
                .recent(10)
                .unwrap()
                .is_empty()
        );
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn secrets_never_reach_the_file() {
        let AuditEvent::Write {
            statement,
            redacted,
            ..
        } = AuditEvent::write(
            "ALTER ROLE app PASSWORD 'hunter2'",
            StatementKind::Ddl,
            true,
        )
        else {
            unreachable!()
        };
        assert!(redacted);
        assert!(!statement.contains("hunter2"), "{statement}");
        assert!(statement.contains("ALTER ROLE app"));
    }

    #[cfg(unix)]
    #[test]
    fn the_file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("quarry-audit-perm-{}", std::process::id()));
        let log = AuditLog::new(&dir);
        log.record(&conn(), AuditEvent::Lock).unwrap();
        let mode = std::fs::metadata(log.path()).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn long_statements_are_cut_and_marked() {
        let AuditEvent::Write {
            statement,
            truncated,
            ..
        } = AuditEvent::write(&"x".repeat(25_000), StatementKind::Write, false)
        else {
            unreachable!()
        };
        assert!(truncated);
        assert_eq!(statement.len(), MAX_STATEMENT_CHARS);
    }

    #[test]
    fn unwritable_location_is_an_error() {
        // A path under a regular file cannot be created.
        let file = std::env::temp_dir().join(format!("quarry-audit-file-{}", std::process::id()));
        std::fs::write(&file, "x").unwrap();
        let log = AuditLog::new(&file.join("sub"));
        assert!(log.record(&conn(), AuditEvent::Lock).is_err());
        std::fs::remove_file(file).ok();
    }
}
