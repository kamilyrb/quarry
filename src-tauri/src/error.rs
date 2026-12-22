use serde::Serialize;

use crate::classifier::ReadOnlyViolation;

/// Errors returned to the frontend as `{ code, message, ...details }`.
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid workspace file: {0}")]
    Json(#[from] serde_json::Error),
    #[error("{0}")]
    Invalid(String),
    #[error("keychain error: {0}")]
    Keychain(String),
    /// The audit log could not be written, so the action was not performed (ADR-0016).
    #[error("audit log unavailable: {0}")]
    Audit(String),
    /// The SSH tunnel through the group's bastion could not be opened or broke (ADR-0028).
    #[error("SSH tunnel: {0}")]
    Tunnel(String),
    /// The database auth proxy the app starts for a connection did not start or broke (ADR-0038).
    #[error("database proxy: {0}")]
    Proxy(String),
    /// The local query history could not be read or written (ADR-0018).
    #[error("query history unavailable: {0}")]
    History(String),
    /// The connection was lost during COMMIT: the write may or may not have been committed.
    #[error("the connection was lost during COMMIT; check whether the change was applied: {0}")]
    CommitUnknown(String),
    #[error("not connected")]
    NotConnected,
    #[error("{0}")]
    ReadOnly(#[from] ReadOnlyViolation),
    #[error("could not parse SQL: {0}")]
    Parse(String),
    #[error("run one statement at a time")]
    MultipleStatements,
    #[error("nothing to run")]
    EmptyQuery,
    /// Stop was pressed before the statement started; it never ran.
    #[error("cancelled before it started")]
    Cancelled,
    /// The session no longer matches what the safety layers assume; nothing was executed.
    #[error("unsafe session: {0}")]
    UnsafeSession(String),
    #[error("function {0} is volatile and not allowed on a read-only connection")]
    VolatileFunction(String),
    #[error("{0}")]
    ConfirmationRequired(String),
    #[error("{message}")]
    Db {
        message: String,
        sqlstate: Option<String>,
        /// 1-based character position inside the executed statement, when the server reports one.
        position: Option<u32>,
    },
}

impl AppError {
    pub fn code(&self) -> &'static str {
        match self {
            AppError::Io(_) => "io",
            AppError::Json(_) => "invalid_workspace",
            AppError::Invalid(_) => "invalid",
            AppError::Keychain(_) => "keychain",
            AppError::Audit(_) => "audit",
            AppError::History(_) => "history",
            AppError::Tunnel(_) => "tunnel",
            AppError::Proxy(_) => "proxy",
            AppError::CommitUnknown(_) => "commit_unknown",
            AppError::NotConnected => "not_connected",
            AppError::ReadOnly(_) => "read_only_violation",
            AppError::Parse(_) => "parse_error",
            AppError::MultipleStatements => "multiple_statements",
            AppError::EmptyQuery => "empty_query",
            AppError::Cancelled => "cancelled",
            AppError::UnsafeSession(_) => "unsafe_session",
            AppError::VolatileFunction(_) => "volatile_function",
            AppError::ConfirmationRequired(_) => "confirmation_required",
            AppError::Db { .. } => "db",
        }
    }
}

impl From<tokio_postgres::Error> for AppError {
    fn from(e: tokio_postgres::Error) -> Self {
        match e.as_db_error() {
            Some(db) => AppError::Db {
                message: db.message().to_string(),
                sqlstate: Some(db.code().code().to_string()),
                position: match db.position() {
                    Some(tokio_postgres::error::ErrorPosition::Original(p)) => Some(*p),
                    _ => None,
                },
            },
            None => AppError::Db {
                message: e.to_string(),
                sqlstate: None,
                position: None,
            },
        }
    }
}

impl Serialize for AppError {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = s.serialize_map(None)?;
        map.serialize_entry("code", self.code())?;
        map.serialize_entry("message", &self.to_string())?;
        match self {
            AppError::Db {
                sqlstate, position, ..
            } => {
                map.serialize_entry("sqlstate", sqlstate)?;
                map.serialize_entry("position", position)?;
            }
            AppError::ReadOnly(ReadOnlyViolation::NotRead { kind, start, end }) => {
                map.serialize_entry("kind", kind)?;
                map.serialize_entry("start", start)?;
                map.serialize_entry("end", end)?;
            }
            _ => {}
        }
        map.end()
    }
}

pub type AppResult<T> = Result<T, AppError>;

impl From<rusqlite::Error> for AppError {
    fn from(e: rusqlite::Error) -> Self {
        AppError::History(e.to_string())
    }
}
