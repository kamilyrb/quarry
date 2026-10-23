//! PostgreSQL sessions and query execution (ADR-0004, ADR-0010, ADR-0011).
//!
//! Read-only sessions are protected by independent layers, all applied here:
//! 1. the mode comes from the stored connection (`Connection::opens_read_only`), never from the call,
//!    and lowering a stored connection's safety needs a separate confirmed command (`workspace.rs`),
//! 2. every statement goes through [`classifier::check_read_only`] (fail closed),
//! 3. every statement runs in its own `READ ONLY` transaction, sent alone over the extended protocol,
//!    after the session settings the classifier relies on have been forced and verified, and after
//!    the volatile functions it calls have been looked up in `pg_catalog`,
//! 4. at connect time the role's dangerous privileges are reported as warnings (a read-only role is
//!    the only way to cover functions hidden inside views).
//!
//! If the transaction state is ever unknown (a failed `ROLLBACK`), the session is closed instead of
//! running the next statement in it.

mod value;

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use futures_util::{StreamExt, pin_mut};
use postgres_native_tls::MakeTlsConnector;
use serde::Serialize;
use tokio::sync::Mutex;
use tokio_postgres::config::SslMode;
use tokio_postgres::{CancelToken, Client, Config, GenericClient, NoTls, Transaction};

use crate::classifier::{self, Statement, StatementKind};
use crate::domain::Connection;
use crate::error::{AppError, AppResult};
use value::Cell;

/// Rows returned to the UI per query until paging lands with the result grid.
pub const ROW_LIMIT: usize = 1000;
/// Read-only sessions must not hold a snapshot, or queue behind a lock, on prod for long.
const READ_ONLY_STATEMENT_TIMEOUT: &str = "300s";
const READ_ONLY_LOCK_TIMEOUT: &str = "5s";
const READ_ONLY_IDLE_IN_TX_TIMEOUT: &str = "60s";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

const SETTINGS_CHECK: &str = "SELECT current_setting('standard_conforming_strings'), \
    current_setting('transaction_read_only'), current_setting('statement_timeout'), \
    current_setting('lock_timeout')";

/// User-defined code the statement might run that is marked volatile: functions and operators with a
/// name the statement uses (aggregates judged by their support functions), and casts or domain checks
/// on the types it casts to. Objects created by initdb (OID below 16384) are built-ins and covered by
/// the classifier's denylist; everything else is checked, whatever schema it lives in. Matching by name
/// across schemas and overloads over-approximates.
const VOLATILE_CHECK: &str = "\
    WITH candidates(fn, label) AS ( \
      SELECT p.oid, p.oid::regprocedure::text FROM pg_proc p \
      WHERE p.proname::text = ANY($1::text[]) AND p.oid >= 16384 \
      UNION ALL \
      SELECT o.oprcode::oid, o.oid::regoperator::text FROM pg_operator o \
      WHERE o.oprname::text = ANY($2::text[]) AND (o.oid >= 16384 OR o.oprcode::oid >= 16384) \
      UNION ALL \
      SELECT c.castfunc, format('cast %s -> %s', c.castsource::regtype, c.casttarget::regtype) \
      FROM pg_type t JOIN pg_cast c ON t.oid IN (c.casttarget, c.castsource) \
      WHERE t.typname::text = ANY($3::text[]) AND c.castfunc <> 0 AND (c.oid >= 16384 OR t.oid >= 16384) \
    ) \
    SELECT c.label FROM candidates c JOIN pg_proc p ON p.oid = c.fn \
    WHERE p.provolatile = 'v' OR EXISTS ( \
      SELECT 1 FROM pg_aggregate a JOIN pg_proc s ON s.oid IN (a.aggtransfn, a.aggfinalfn, a.aggcombinefn, \
        a.aggserialfn, a.aggdeserialfn, a.aggmtransfn, a.aggminvtransfn, a.aggmfinalfn) \
      WHERE a.aggfnoid = p.oid AND s.provolatile = 'v') \
    UNION ALL \
    SELECT 'domain ' || t.oid::regtype::text FROM pg_type t \
    WHERE t.typname::text = ANY($3::text[]) AND t.oid >= 16384 AND t.typtype = 'd' \
      AND EXISTS (SELECT 1 FROM pg_constraint k WHERE k.contypid = t.oid) \
    LIMIT 1";

const ADVISORY_LOCKS: &str =
    "SELECT count(*) FROM pg_locks WHERE locktype = 'advisory' AND pid = pg_backend_pid()";

const PRIVILEGES: &str = "\
    SELECT r.rolsuper, \
      pg_has_role(current_user, 'pg_signal_backend', 'MEMBER'), \
      COALESCE((SELECT pg_has_role(current_user, oid, 'MEMBER') FROM pg_roles \
                WHERE rolname = 'pg_write_all_data'), false), \
      EXISTS (SELECT 1 FROM pg_extension WHERE extname = 'dblink'), \
      EXISTS (SELECT 1 FROM pg_extension WHERE extname = 'postgres_fdw') \
    FROM pg_roles r WHERE r.rolname = current_user";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    ReadOnly,
    ReadWrite,
}

/// Things layers 1-3 cannot fully prevent on a read-only session; the UI keeps them visible.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SessionWarning {
    Superuser,
    CanSignalBackends,
    CanWriteAllData,
    DblinkInstalled,
    PostgresFdwInstalled,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    pub connection_id: String,
    pub mode: Mode,
    pub server_version: String,
    pub encrypted: bool,
    pub warnings: Vec<SessionWarning>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Column {
    pub name: String,
    #[serde(rename = "type")]
    pub type_name: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QueryResult {
    pub statement: Statement,
    pub columns: Vec<Column>,
    pub rows: Vec<Vec<serde_json::Value>>,
    /// More rows exist than [`ROW_LIMIT`]; they were not fetched.
    pub truncated: bool,
    /// Rows changed by a write, or rows returned by a read (unknown when truncated).
    pub rows_affected: Option<u64>,
    pub duration_ms: u64,
}

#[derive(Clone)]
enum Tls {
    /// Only for loopback hosts.
    None,
    Native(MakeTlsConnector),
}

pub struct Session {
    mode: Mode,
    /// `None` once the session was closed because its transaction state became unknown.
    client: Mutex<Option<Client>>,
    cancel: CancelToken,
    tls: Tls,
    /// A cancel request is only sent while a user statement is running.
    running: AtomicBool,
    /// Set by [`Sessions::close`]; checked after taking the client lock and again right before the user
    /// statement starts, so nothing queued or in setup runs after a disconnect or a connection edit.
    closed: AtomicBool,
    server_version: String,
    warnings: Vec<SessionWarning>,
}

fn is_loopback(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

impl Session {
    pub async fn connect(conn: &Connection, password: Option<&str>) -> AppResult<Session> {
        let mode = if conn.opens_read_only() {
            Mode::ReadOnly
        } else {
            Mode::ReadWrite
        };
        let mut cfg = Config::new();
        cfg.host(&conn.host)
            .port(conn.port)
            .dbname(&conn.database)
            .user(&conn.user)
            .application_name("SocViewer")
            .connect_timeout(CONNECT_TIMEOUT);
        if let Some(pw) = password {
            cfg.password(pw);
        }

        // Anything off this machine needs TLS with a verified certificate (ADR-0011). Custom CAs and
        // SSH tunnels arrive in phase 2.
        let (client, tls) = if is_loopback(&conn.host) {
            let (client, connection) = cfg.connect(NoTls).await?;
            tokio::spawn(async move {
                // Ends when the client is dropped or the server goes away; errors surface on the next query.
                let _ = connection.await;
            });
            (client, Tls::None)
        } else {
            cfg.ssl_mode(SslMode::Require);
            let connector = native_tls::TlsConnector::new()
                .map(MakeTlsConnector::new)
                .map_err(|e| AppError::Invalid(format!("TLS setup failed: {e}")))?;
            let (client, connection) = cfg.connect(connector.clone()).await?;
            tokio::spawn(async move {
                let _ = connection.await;
            });
            (client, Tls::Native(connector))
        };

        // Session-level defaults too, so a server or role default cannot leave them off.
        let session_setup = match mode {
            Mode::ReadOnly => format!(
                "SET standard_conforming_strings = on; SET default_transaction_read_only = on; \
                 SET statement_timeout = '{READ_ONLY_STATEMENT_TIMEOUT}'; \
                 SET lock_timeout = '{READ_ONLY_LOCK_TIMEOUT}'; \
                 SET idle_in_transaction_session_timeout = '{READ_ONLY_IDLE_IN_TX_TIMEOUT}'"
            ),
            Mode::ReadWrite => "SET standard_conforming_strings = on".into(),
        };
        client.batch_execute(&session_setup).await?;
        let server_version = client.query_one("SHOW server_version", &[]).await?.get(0);
        let warnings = match mode {
            Mode::ReadOnly => privilege_warnings(&client).await?,
            Mode::ReadWrite => Vec::new(),
        };

        Ok(Session {
            mode,
            cancel: client.cancel_token(),
            client: Mutex::new(Some(client)),
            tls,
            running: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            server_version,
            warnings,
        })
    }

    pub fn info(&self, connection_id: &str) -> SessionInfo {
        SessionInfo {
            connection_id: connection_id.to_string(),
            mode: self.mode,
            server_version: self.server_version.clone(),
            encrypted: matches!(self.tls, Tls::Native(_)),
            warnings: self.warnings.clone(),
        }
    }

    /// Classifies `sql`, applies the read-only rules and runs the single statement it contains.
    pub async fn execute(&self, sql: &str) -> AppResult<QueryResult> {
        let statements = match self.mode {
            Mode::ReadOnly => classifier::check_read_only(sql)?,
            Mode::ReadWrite => classifier::classify(sql)
                .map_err(|classifier::ClassifyError::Parse(m)| AppError::Parse(m))?,
        };
        let statement = match statements.as_slice() {
            [] => return Err(AppError::EmptyQuery),
            [one] => one.clone(),
            _ => return Err(AppError::MultipleStatements),
        };
        self.run(statement, sql).await
    }

    /// Layers 3 and up on their own. Callers must have classified `statement` already; tests call this
    /// directly to prove the database rejects writes even when the classifier is bypassed.
    async fn run(&self, statement: Statement, sql: &str) -> AppResult<QueryResult> {
        let text = statement.text(sql).to_owned();
        let mut guard = self.client.lock().await;
        if self.closed.load(Ordering::SeqCst) {
            *guard = None;
        }
        let client = guard.as_mut().ok_or(AppError::NotConnected)?;
        match self.mode {
            Mode::ReadOnly => {
                let result = run_read_only(client, statement, &text, &self.flags()).await;
                if result.is_err() {
                    // The transaction may still be open (e.g. a cancel hit BEGIN). If we cannot get back
                    // to a known state, close the session rather than run anything else in it.
                    if client.batch_execute("ROLLBACK").await.is_err() {
                        *guard = None;
                        return result;
                    }
                }
                match advisory_lock_check(client).await {
                    Ok(None) => result,
                    Ok(Some(released)) => Err(released),
                    // Cannot tell whether a lock is still held: do not keep using the session.
                    Err(e) => {
                        *guard = None;
                        Err(e)
                    }
                }
            }
            Mode::ReadWrite => {
                // Transaction statements carry no expressions to hide, and must still work (e.g. ROLLBACK)
                // inside an aborted transaction, where the SET below would fail.
                if statement.kind != StatementKind::TxControl {
                    client
                        .batch_execute("SET standard_conforming_strings = on")
                        .await?;
                    verify_settings(&*client, false).await?;
                }
                with_running(&self.flags(), fetch_all(&*client, statement, &text)).await
            }
        }
    }

    fn flags(&self) -> Flags<'_> {
        Flags {
            running: &self.running,
            closed: &self.closed,
        }
    }

    /// Cancels the user statement that is running right now, if any.
    pub async fn cancel(&self) -> AppResult<()> {
        if !self.running.load(Ordering::SeqCst) {
            return Ok(());
        }
        match &self.tls {
            Tls::None => self.cancel.cancel_query(NoTls).await?,
            Tls::Native(c) => self.cancel.cancel_query(c.clone()).await?,
        }
        Ok(())
    }
}

async fn run_read_only(
    client: &mut Client,
    statement: Statement,
    text: &str,
    flags: &Flags<'_>,
) -> AppResult<QueryResult> {
    let tx = client.build_transaction().read_only(true).start().await?;
    // `SET LOCAL` keeps the values even behind a transaction-pooling proxy.
    tx.batch_execute(&format!(
        "SET LOCAL standard_conforming_strings = on; \
         SET LOCAL statement_timeout = '{READ_ONLY_STATEMENT_TIMEOUT}'; \
         SET LOCAL lock_timeout = '{READ_ONLY_LOCK_TIMEOUT}'"
    ))
    .await?;
    verify_settings(&tx, true).await?;
    check_volatile(&tx, &statement).await?;
    let result = with_running(flags, fetch_portal(&tx, statement, text)).await?;
    // Always roll back: the statement was a read, and this also discards session changes such as
    // `set_config(..., false)`.
    tx.rollback().await?;
    Ok(result)
}

struct Flags<'a> {
    running: &'a AtomicBool,
    closed: &'a AtomicBool,
}

/// Marks the user statement as running (so a cancel reaches it), unless the session was closed. Paired
/// with `Sessions::close` (set closed, then cancel if running), one of the two always sees the other.
async fn with_running<T>(flags: &Flags<'_>, f: impl Future<Output = AppResult<T>>) -> AppResult<T> {
    flags.running.store(true, Ordering::SeqCst);
    let out = if flags.closed.load(Ordering::SeqCst) {
        Err(AppError::NotConnected)
    } else {
        f.await
    };
    flags.running.store(false, Ordering::SeqCst);
    out
}

/// The classifier parses with `standard_conforming_strings = on`; if the server disagreed, a string
/// literal could end somewhere else and hide SQL from layer 2 (ADR-0010).
async fn verify_settings(client: &impl GenericClient, read_only: bool) -> AppResult<()> {
    let row = client.query_one(SETTINGS_CHECK, &[]).await?;
    let get = |i: usize| -> String { row.get(i) };
    let (scs, ro, timeout, lock_timeout) = (get(0), get(1), get(2), get(3));
    if scs != "on" {
        return Err(AppError::UnsafeSession(format!(
            "standard_conforming_strings is {scs}"
        )));
    }
    if read_only {
        if ro != "on" {
            return Err(AppError::UnsafeSession(
                "transaction is not read-only".into(),
            ));
        }
        for (name, value) in [
            ("statement_timeout", &timeout),
            ("lock_timeout", &lock_timeout),
        ] {
            if value == "0" || value.is_empty() {
                return Err(AppError::UnsafeSession(format!("{name} is not set")));
            }
        }
    }
    Ok(())
}

/// A volatile user or extension function can do anything a built-in can (`pg_terminate_backend`,
/// `dblink_exec`, advisory locks) without the classifier seeing it.
async fn check_volatile(tx: &Transaction<'_>, statement: &Statement) -> AppResult<()> {
    if let Some(row) = tx
        .query_opt(
            VOLATILE_CHECK,
            &[&statement.functions, &statement.operators, &statement.types],
        )
        .await?
    {
        return Err(AppError::VolatileFunction(row.get(0)));
    }
    Ok(())
}

/// Advisory locks survive `ROLLBACK`. If a statement took one anyway, release it and return the
/// error to report instead of the statement's result.
async fn advisory_lock_check(client: &Client) -> AppResult<Option<AppError>> {
    let held: i64 = client.query_one(ADVISORY_LOCKS, &[]).await?.get(0);
    if held == 0 {
        return Ok(None);
    }
    client
        .batch_execute("SELECT pg_advisory_unlock_all()")
        .await?;
    Ok(Some(AppError::UnsafeSession(
        "the statement took an advisory lock; it was released".into(),
    )))
}

async fn privilege_warnings(client: &Client) -> AppResult<Vec<SessionWarning>> {
    let row = client.query_one(PRIVILEGES, &[]).await?;
    Ok([
        SessionWarning::Superuser,
        SessionWarning::CanSignalBackends,
        SessionWarning::CanWriteAllData,
        SessionWarning::DblinkInstalled,
        SessionWarning::PostgresFdwInstalled,
    ]
    .into_iter()
    .enumerate()
    .filter(|(i, _)| row.get::<_, bool>(*i))
    .map(|(_, w)| w)
    .collect())
}

fn columns(prepared: &tokio_postgres::Statement) -> Vec<Column> {
    prepared
        .columns()
        .iter()
        .map(|c| Column {
            name: c.name().to_string(),
            type_name: c.type_().name().to_string(),
        })
        .collect()
}

fn cells(row: &tokio_postgres::Row) -> AppResult<Vec<serde_json::Value>> {
    Ok((0..row.len())
        .map(|i| row.try_get::<_, Cell>(i).map(|c| c.0))
        .collect::<Result<Vec<_>, _>>()?)
}

/// Read-only path: a portal fetches at most `ROW_LIMIT + 1` rows, so the server stops there instead of
/// producing (and sending) the whole result.
async fn fetch_portal(
    tx: &Transaction<'_>,
    statement: Statement,
    text: &str,
) -> AppResult<QueryResult> {
    let started = Instant::now();
    let prepared = tx.prepare(text).await?;
    let portal = tx.bind(&prepared, &[]).await?;
    let mut fetched = tx.query_portal(&portal, (ROW_LIMIT + 1) as i32).await?;
    let truncated = fetched.len() > ROW_LIMIT;
    fetched.truncate(ROW_LIMIT);
    let rows = fetched.iter().map(cells).collect::<AppResult<Vec<_>>>()?;
    Ok(QueryResult {
        statement,
        columns: columns(&prepared),
        rows_affected: (!truncated).then_some(rows.len() as u64),
        rows,
        truncated,
        duration_ms: started.elapsed().as_millis() as u64,
    })
}

/// Read-write path: no wrapping transaction, so writes, `VACUUM` and the user's own `BEGIN` behave as
/// typed. The statement is still sent alone with the extended protocol.
async fn fetch_all(client: &Client, statement: Statement, text: &str) -> AppResult<QueryResult> {
    let started = Instant::now();
    let prepared = client.prepare(text).await?;
    let stream = client
        .query_raw(&prepared, std::iter::empty::<i32>())
        .await?;
    pin_mut!(stream);

    let mut rows = Vec::new();
    let mut truncated = false;
    while let Some(row) = stream.next().await {
        let row = row?;
        if rows.len() == ROW_LIMIT {
            truncated = true;
            break;
        }
        rows.push(cells(&row)?);
    }
    let rows_affected = if truncated {
        None
    } else {
        stream.rows_affected()
    };
    Ok(QueryResult {
        statement,
        columns: columns(&prepared),
        rows,
        truncated,
        rows_affected,
        duration_ms: started.elapsed().as_millis() as u64,
    })
}

#[derive(Default)]
struct SessionsInner {
    open: HashMap<String, Arc<Session>>,
    /// Bumped on every close; a connect that started before a close must not install its session.
    generation: HashMap<String, u64>,
}

/// Open sessions keyed by connection id.
#[derive(Default)]
pub struct Sessions(Mutex<SessionsInner>);

impl Sessions {
    /// Read before loading the connection, pass to [`Self::insert`].
    pub async fn generation(&self, id: &str) -> u64 {
        self.0.lock().await.generation.get(id).copied().unwrap_or(0)
    }

    /// Installs `session` unless the connection was saved or closed since `generation` was read.
    pub async fn insert(
        &self,
        id: String,
        generation: u64,
        session: Session,
    ) -> AppResult<Arc<Session>> {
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
        if let Some(old) = old {
            old.close().await;
        }
        Ok(session)
    }

    pub async fn get(&self, id: &str) -> AppResult<Arc<Session>> {
        self.0
            .lock()
            .await
            .open
            .get(id)
            .cloned()
            .ok_or(AppError::NotConnected)
    }

    /// Stops the session: nothing queued on it runs, and the running statement is cancelled.
    pub async fn close(&self, id: &str) {
        let session = {
            let mut inner = self.0.lock().await;
            *inner.generation.entry(id.to_string()).or_default() += 1;
            inner.open.remove(id)
        };
        if let Some(s) = session {
            s.close().await;
        }
    }
}

impl Session {
    async fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        let _ = self.cancel().await;
    }
}

#[cfg(test)]
mod tests;
