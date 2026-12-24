//! Driver abstraction (ADR-0032): what every database engine provides, and the dispatch from a
//! connection's [`Engine`] to its driver.
//!
//! - [`Driver`] is the session contract: connect, session info, execute, cancel, the metadata tree
//!   and the write unlock. A new engine implements it and gets a [`Session`] variant.
//! - [`classify`], [`mask`] and [`capabilities`] are the parts that need no session.
//! - Everything else (health, structure, diagram, grid edits, estimates, paging, full export) is
//!   optional: a driver lists it in its [`Capability`] list and the commands reach it through
//!   [`Session::postgres`], which refuses an engine that does not list it.
//!
//! The safety rules are not optional (ADR-0004, ADR-0032 §4): every driver's `connect` takes the
//! mode from the stored connection, and its `execute_with` refuses on a read-only session whatever
//! its classifier does not recognise as a read (fail closed).

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use tokio::sync::Mutex;

use crate::classifier::{self, ClassifyError, Statement};
use crate::db::{self, ColumnInfo, ExecOptions, QueryResult, SchemaTree, SessionInfo};
use crate::domain::{Connection, Engine};
use crate::error::{AppError, AppResult};

/// Optional features of an engine. The frontend hides what is not listed; the backend refuses it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Capability {
    /// The server itself refuses writes in a read-only session (layer 3 of ADR-0004).
    ReadOnlyTransaction,
    /// Planner estimate of the rows a write would touch (ADR-0024).
    Estimate,
    Health,
    GridEdit,
    Diagram,
    /// Structure tab and generated DDL (ADR-0019).
    Structure,
    /// Result pages by running the SELECT again (ADR-0027).
    Paging,
    /// "All rows" export streamed to a file (ADR-0027, ADR-0030).
    FullExport,
}

/// One open session of an engine. The engine-specific session type implements this.
#[allow(async_fn_in_trait)] // Crate-internal; every caller names a concrete type, so `Send` is inferred.
pub trait Driver: Sized {
    /// The mode comes from `conn` (`Connection::opens_read_only`), never from the caller. `ssh` is
    /// the bastion of the connection's group (ADR-0028).
    async fn connect(
        conn: &Connection,
        password: Option<&str>,
        ssh: Option<&str>,
    ) -> AppResult<Self>;
    fn capabilities(&self) -> &'static [Capability];
    fn info(&self, connection_id: &str) -> SessionInfo;
    /// The connection as it was when the session opened.
    fn connection(&self) -> &Connection;
    /// Classifies `sql`, applies the read-only rules (fail closed) and runs its single statement.
    async fn execute_with(&self, sql: &str, opts: ExecOptions<'_>) -> AppResult<QueryResult>;
    /// Cancels the running statement and any that is waiting to start.
    async fn cancel(&self) -> AppResult<()>;
    /// Nothing queued runs afterwards; the running statement is cancelled.
    async fn close(&self);
    async fn schema_tree(&self) -> AppResult<SchemaTree>;
    async fn columns(&self, relation: u32) -> AppResult<Vec<ColumnInfo>>;

    // Production write unlock (ADR-0016).
    fn check_unlock(&self, minutes: u32, confirmation: &str) -> AppResult<()>;
    fn start_unlock(&self, duration: Duration) -> u64;
    fn lock_writes(&self) -> bool;
    fn is_current_unlock(&self, id: u64) -> bool;
    fn unlocked_until(&self) -> Option<chrono::DateTime<chrono::Utc>>;
    fn expire(&self, id: u64) -> bool;
}

/// Splits `sql` into statements and classifies each with the engine's own parser.
pub fn classify(engine: Engine, sql: &str) -> Result<Vec<Statement>, ClassifyError> {
    match engine {
        Engine::Postgres => classifier::classify(sql),
    }
}

/// `sql` with its literals and comments removed, for text written to disk; `None` when that cannot
/// be done with certainty (the caller then stores no text).
pub fn mask(engine: Engine, sql: &str) -> Option<String> {
    match engine {
        Engine::Postgres => crate::redact::mask(sql),
    }
}

pub fn capabilities(engine: Engine) -> &'static [Capability] {
    match engine {
        Engine::Postgres => db::CAPABILITIES,
    }
}

#[derive(Debug, Serialize)]
pub struct EngineInfo {
    pub engine: Engine,
    pub capabilities: &'static [Capability],
}

/// Every engine this build supports, for the frontend.
pub fn engines() -> Vec<EngineInfo> {
    [Engine::Postgres]
        .into_iter()
        .map(|engine| EngineInfo {
            engine,
            capabilities: capabilities(engine),
        })
        .collect()
}

/// A session of whichever engine the connection uses.
pub enum Session {
    Postgres(db::Session),
}

/// Runs `$body` on the engine's own session.
macro_rules! each {
    ($session:expr, $s:ident => $body:expr) => {
        match $session {
            Session::Postgres($s) => $body,
        }
    };
}

impl Session {
    /// The PostgreSQL session behind an optional feature, or a refusal when the engine does not
    /// list `needs`.
    pub fn postgres(&self, needs: Capability) -> AppResult<&db::Session> {
        if !self.capabilities().contains(&needs) {
            return Err(AppError::Invalid(format!(
                "{needs:?} is not supported for this database engine"
            )));
        }
        each!(self, s => Ok(s))
    }

    /// Whether the session gave up its connection; a caller that keeps sessions opens a new one.
    pub async fn is_lost(&self) -> bool {
        each!(self, s => s.is_lost().await)
    }
}

impl Driver for Session {
    async fn connect(
        conn: &Connection,
        password: Option<&str>,
        ssh: Option<&str>,
    ) -> AppResult<Self> {
        Ok(match conn.engine {
            Engine::Postgres => {
                Session::Postgres(db::Session::connect_via(conn, password, ssh).await?)
            }
        })
    }
    fn capabilities(&self) -> &'static [Capability] {
        each!(self, s => Driver::capabilities(s))
    }
    fn info(&self, connection_id: &str) -> SessionInfo {
        each!(self, s => Driver::info(s, connection_id))
    }
    fn connection(&self) -> &Connection {
        each!(self, s => Driver::connection(s))
    }
    async fn execute_with(&self, sql: &str, opts: ExecOptions<'_>) -> AppResult<QueryResult> {
        each!(self, s => Driver::execute_with(s, sql, opts).await)
    }
    async fn cancel(&self) -> AppResult<()> {
        each!(self, s => Driver::cancel(s).await)
    }
    async fn close(&self) {
        each!(self, s => Driver::close(s).await)
    }
    async fn schema_tree(&self) -> AppResult<SchemaTree> {
        each!(self, s => Driver::schema_tree(s).await)
    }
    async fn columns(&self, relation: u32) -> AppResult<Vec<ColumnInfo>> {
        each!(self, s => Driver::columns(s, relation).await)
    }
    fn check_unlock(&self, minutes: u32, confirmation: &str) -> AppResult<()> {
        each!(self, s => Driver::check_unlock(s, minutes, confirmation))
    }
    fn start_unlock(&self, duration: Duration) -> u64 {
        each!(self, s => Driver::start_unlock(s, duration))
    }
    fn lock_writes(&self) -> bool {
        each!(self, s => Driver::lock_writes(s))
    }
    fn is_current_unlock(&self, id: u64) -> bool {
        each!(self, s => Driver::is_current_unlock(s, id))
    }
    fn unlocked_until(&self) -> Option<chrono::DateTime<chrono::Utc>> {
        each!(self, s => Driver::unlocked_until(s))
    }
    fn expire(&self, id: u64) -> bool {
        each!(self, s => Driver::expire(s, id))
    }
}

struct SessionsInner<S> {
    open: HashMap<String, Arc<S>>,
    /// Bumped on every close; a connect that started before a close must not install its session.
    generation: HashMap<String, u64>,
}

/// Open sessions keyed by connection id.
pub struct Sessions<S = Session>(Mutex<SessionsInner<S>>);

impl<S> Default for Sessions<S> {
    fn default() -> Self {
        Sessions(Mutex::new(SessionsInner {
            open: HashMap::new(),
            generation: HashMap::new(),
        }))
    }
}

impl<S: Driver> Sessions<S> {
    /// Read before loading the connection, pass to [`Self::insert`].
    pub async fn generation(&self, id: &str) -> u64 {
        self.0.lock().await.generation.get(id).copied().unwrap_or(0)
    }

    /// Installs `session` unless the connection was saved or closed since `generation` was read.
    pub async fn insert(
        &self,
        id: String,
        generation: u64,
        session: S,
    ) -> AppResult<(Arc<S>, Option<Arc<S>>)> {
        let session = Arc::new(session);
        let old = {
            let mut inner = self.0.lock().await;
            if inner.generation.get(&id).copied().unwrap_or(0) != generation {
                return Err(AppError::UnsafeSession(
                    "the connection changed while connecting; connect again".into(),
                ));
            }
            inner.open.insert(id, session.clone())
        };
        if let Some(old) = &old {
            old.close().await;
        }
        Ok((session, old))
    }

    pub async fn get(&self, id: &str) -> AppResult<Arc<S>> {
        self.0
            .lock()
            .await
            .open
            .get(id)
            .cloned()
            .ok_or(AppError::NotConnected)
    }

    /// Stops the session: nothing queued on it runs, and the running statement is cancelled.
    /// Returns it, so the caller can record an unlock that ended with it.
    pub async fn close(&self, id: &str) -> Option<Arc<S>> {
        let session = {
            let mut inner = self.0.lock().await;
            *inner.generation.entry(id.to_string()).or_default() += 1;
            inner.open.remove(id)
        };
        if let Some(s) = &session {
            s.close().await;
        }
        session
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn postgres_lists_every_optional_feature() {
        let caps = capabilities(Engine::Postgres);
        for c in [
            Capability::ReadOnlyTransaction,
            Capability::Estimate,
            Capability::Health,
            Capability::GridEdit,
            Capability::Diagram,
            Capability::Structure,
            Capability::Paging,
            Capability::FullExport,
        ] {
            assert!(caps.contains(&c), "{c:?}");
        }
        assert_eq!(
            serde_json::to_value(engines()).unwrap()[0]["capabilities"][0],
            "read-only-transaction"
        );
    }

    #[test]
    fn classification_and_masking_go_through_the_engine() {
        let stmts = classify(Engine::Postgres, "DELETE FROM t").unwrap();
        assert_eq!(stmts[0].kind, classifier::StatementKind::Write);
        assert!(classify(Engine::Postgres, "SELEC 1").is_err());
        assert_eq!(
            mask(Engine::Postgres, "SELECT 'secret'").as_deref(),
            Some("SELECT $1")
        );
        assert_eq!(mask(Engine::Postgres, "SELEC 'secret'"), None);
    }
}
