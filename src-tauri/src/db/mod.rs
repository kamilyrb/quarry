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

pub mod metadata;
mod value;

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use futures_util::{StreamExt, pin_mut};
use postgres_native_tls::MakeTlsConnector;
use serde::Serialize;
use tokio::sync::Mutex;
use tokio_postgres::config::SslMode;
use tokio_postgres::types::ToSql;
use tokio_postgres::{
    CancelToken, Client, Config, GenericClient, NoTls, Row, SimpleQueryMessage, Transaction,
};

use crate::classifier::{self, Statement, StatementKind};
use crate::domain::Connection;
use crate::error::{AppError, AppResult};
pub use metadata::{ColumnInfo, SchemaTree};
use value::Cell;

/// Rows returned to the UI per query until paging lands with the result grid.
pub const ROW_LIMIT: usize = 1000;
/// Upper bound for a requested row limit: every row crosses IPC as JSON and lives in the webview.
pub const MAX_ROW_LIMIT: usize = 100_000;
/// Read-only sessions must not hold a snapshot, or queue behind a lock, on prod for long.
const READ_ONLY_STATEMENT_TIMEOUT: &str = "300s";
const READ_ONLY_LOCK_TIMEOUT: &str = "5s";
const READ_ONLY_IDLE_IN_TX_TIMEOUT: &str = "60s";
/// Schema browsing must stay snappy and never hold prod for long.
const CATALOG_STATEMENT_TIMEOUT: &str = "30s";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// `SHOW` is a command, not a function call, so no object in the user's `search_path` can shadow it.
const SETTINGS_SHOW: &str = "SHOW standard_conforming_strings; SHOW transaction_read_only; \
    SHOW statement_timeout; SHOW lock_timeout";
/// Our own checks inside the user's transaction run with this path, so a function or operator planted
/// in a schema the user searches (e.g. `public.obj_description`) cannot run in their place.
const PINNED_SEARCH_PATH: &str = "SET LOCAL search_path = pg_catalog, pg_temp";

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

/// Runs outside any transaction, so it is fully qualified instead of relying on a pinned path.
const ADVISORY_LOCKS: &str = "SELECT pg_catalog.count(*) FROM pg_catalog.pg_locks \
    WHERE locktype OPERATOR(pg_catalog.=) 'advisory' AND pid OPERATOR(pg_catalog.=) pg_catalog.pg_backend_pid()";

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
    /// More rows exist than the row limit; they were not fetched.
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
    /// Bumped by every cancel. A statement that was waiting (for the client lock, or in its setup)
    /// when the user pressed Stop sees a changed value and never starts.
    cancel_epoch: AtomicU64,
    /// Second, always read-only connection for schema browsing (ADR-0014), opened on first use. It never
    /// touches the user's session, transaction or locks. Its config holds the password in memory only.
    meta_config: Config,
    meta: Mutex<Option<Client>>,
    /// Set by [`Sessions::close`]; checked after taking the client lock and again right before the user
    /// statement starts, so nothing queued or in setup runs after a disconnect or a connection edit.
    closed: AtomicBool,
    server_version: String,
    warnings: Vec<SessionWarning>,
}

async fn open_client(cfg: &Config, tls: &Tls) -> AppResult<Client> {
    // The connection task ends when the client is dropped or the server goes away; errors surface on
    // the next query.
    Ok(match tls {
        Tls::None => {
            let (client, connection) = cfg.connect(NoTls).await?;
            tokio::spawn(async move {
                let _ = connection.await;
            });
            client
        }
        Tls::Native(connector) => {
            let (client, connection) = cfg.connect(connector.clone()).await?;
            tokio::spawn(async move {
                let _ = connection.await;
            });
            client
        }
    })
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
        let tls = if is_loopback(&conn.host) {
            Tls::None
        } else {
            cfg.ssl_mode(SslMode::Require);
            native_tls::TlsConnector::new()
                .map(|c| Tls::Native(MakeTlsConnector::new(c)))
                .map_err(|e| AppError::Invalid(format!("TLS setup failed: {e}")))?
        };
        let mut client = open_client(&cfg, &tls).await?;
        let mut meta_config = cfg.clone();
        meta_config.application_name("SocViewer (schema)");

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
            Mode::ReadOnly => privilege_warnings(&mut client).await?,
            Mode::ReadWrite => Vec::new(),
        };

        Ok(Session {
            mode,
            cancel: client.cancel_token(),
            client: Mutex::new(Some(client)),
            tls,
            running: AtomicBool::new(false),
            cancel_epoch: AtomicU64::new(0),
            meta_config,
            meta: Mutex::new(None),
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

    /// Test shorthand for [`Self::execute_with_limit`] with the default limit.
    #[cfg(test)]
    pub async fn execute(&self, sql: &str) -> AppResult<QueryResult> {
        self.execute_with_limit(sql, ROW_LIMIT).await
    }

    /// Classifies `sql`, applies the read-only rules and runs the single statement it contains,
    /// returning at most `limit` rows (clamped to 1..=[`MAX_ROW_LIMIT`]).
    pub async fn execute_with_limit(&self, sql: &str, limit: usize) -> AppResult<QueryResult> {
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
        self.run_with_limit(statement, sql, limit.clamp(1, MAX_ROW_LIMIT))
            .await
    }

    /// Layers 3 and up on their own. Callers must have classified `statement` already; tests call this
    /// directly to prove the database rejects writes even when the classifier is bypassed.
    #[cfg(test)]
    async fn run(&self, statement: Statement, sql: &str) -> AppResult<QueryResult> {
        self.run_with_limit(statement, sql, ROW_LIMIT).await
    }

    async fn run_with_limit(
        &self,
        statement: Statement,
        sql: &str,
        limit: usize,
    ) -> AppResult<QueryResult> {
        let text = statement.text(sql).to_owned();
        // Read before waiting for the lock: a Stop pressed while this statement is queued cancels it.
        let epoch = self.cancel_epoch.load(Ordering::SeqCst);
        let mut guard = self.client.lock().await;
        if self.closed.load(Ordering::SeqCst) {
            *guard = None;
        }
        let client = guard.as_mut().ok_or(AppError::NotConnected)?;
        if self.cancel_epoch.load(Ordering::SeqCst) != epoch {
            return Err(AppError::Cancelled);
        }
        let flags = self.flags(epoch);
        match self.mode {
            Mode::ReadOnly => {
                let result = run_read_only(client, statement, &text, limit, &flags).await;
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
                with_running(&flags, fetch_all(&*client, statement, &text, limit)).await
            }
        }
    }

    /// Runs one of our own catalog queries (never user SQL, so no classifier) on the metadata connection,
    /// inside a `READ ONLY` transaction with a pinned `search_path`, always rolled back.
    async fn catalog_query(
        &self,
        sql: &'static str,
        params: &[&(dyn ToSql + Sync)],
    ) -> AppResult<Vec<Row>> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(AppError::NotConnected);
        }
        let mut guard = self.meta.lock().await;
        if guard.as_ref().is_none_or(|c| c.is_closed()) {
            *guard = Some(self.open_meta().await?);
        }
        let client = guard.as_mut().expect("opened above");
        let result = async {
            let tx = client.build_transaction().read_only(true).start().await?;
            tx.batch_execute(&format!(
                "{PINNED_SEARCH_PATH}; SET LOCAL statement_timeout = '{CATALOG_STATEMENT_TIMEOUT}'; \
                 SET LOCAL lock_timeout = '{READ_ONLY_LOCK_TIMEOUT}'"
            ))
            .await?;
            let rows = tx.query(sql, params).await?;
            tx.rollback().await?;
            Ok::<_, AppError>(rows)
        }
        .await;
        // Unknown transaction state: drop the connection; the next catalog query opens a new one.
        if result.is_err() && client.batch_execute("ROLLBACK").await.is_err() {
            *guard = None;
        }
        result
    }

    async fn open_meta(&self) -> AppResult<Client> {
        let client = open_client(&self.meta_config, &self.tls).await?;
        client
            .batch_execute(&format!(
                "SET default_transaction_read_only = on; SET standard_conforming_strings = on; \
                 SET search_path = pg_catalog, pg_temp; SET statement_timeout = '{CATALOG_STATEMENT_TIMEOUT}'; \
                 SET lock_timeout = '{READ_ONLY_LOCK_TIMEOUT}'; \
                 SET idle_in_transaction_session_timeout = '{READ_ONLY_IDLE_IN_TX_TIMEOUT}'"
            ))
            .await?;
        Ok(client)
    }

    fn flags(&self, epoch: u64) -> Flags<'_> {
        Flags {
            running: &self.running,
            closed: &self.closed,
            cancel_epoch: &self.cancel_epoch,
            epoch,
        }
    }

    /// Cancels the user statement that is running right now, and any that is waiting to start.
    pub async fn cancel(&self) -> AppResult<()> {
        // Bump first, then look at `running`; `with_running` does the opposite order (SeqCst).
        self.cancel_epoch.fetch_add(1, Ordering::SeqCst);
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
    limit: usize,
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
    // Our checks run with a pinned path; the user's statement then runs with the user's own path.
    let user_path = show(&tx, "SHOW search_path").await?;
    tx.batch_execute(PINNED_SEARCH_PATH).await?;
    verify_settings(&tx, true).await?;
    check_volatile(&tx, &statement).await?;
    tx.execute(
        "SELECT pg_catalog.set_config('search_path', $1, true)",
        &[&user_path],
    )
    .await?;
    let result = with_running(flags, fetch_portal(&tx, statement, text, limit)).await?;
    // Always roll back: the statement was a read, and this also discards session changes such as
    // `set_config(..., false)`.
    tx.rollback().await?;
    Ok(result)
}

struct Flags<'a> {
    running: &'a AtomicBool,
    closed: &'a AtomicBool,
    cancel_epoch: &'a AtomicU64,
    /// `cancel_epoch` when the statement was submitted.
    epoch: u64,
}

/// Marks the user statement as running (so a cancel reaches it), unless the session was closed. Paired
/// with `Sessions::close` (set closed, then cancel if running), one of the two always sees the other.
async fn with_running<T>(flags: &Flags<'_>, f: impl Future<Output = AppResult<T>>) -> AppResult<T> {
    flags.running.store(true, Ordering::SeqCst);
    let out = if flags.closed.load(Ordering::SeqCst) {
        Err(AppError::NotConnected)
    } else if flags.cancel_epoch.load(Ordering::SeqCst) != flags.epoch {
        Err(AppError::Cancelled)
    } else {
        f.await
    };
    flags.running.store(false, Ordering::SeqCst);
    out
}

/// The classifier parses with `standard_conforming_strings = on`; if the server disagreed, a string
/// literal could end somewhere else and hide SQL from layer 2 (ADR-0010).
async fn verify_settings(client: &impl GenericClient, read_only: bool) -> AppResult<()> {
    let values = show_all(client, SETTINGS_SHOW).await?;
    let [scs, ro, timeout, lock_timeout] = <[String; 4]>::try_from(values)
        .map_err(|_| AppError::UnsafeSession("could not read the session settings".into()))?;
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

/// Values of one or more `SHOW` commands, in order.
async fn show_all(client: &impl GenericClient, commands: &str) -> AppResult<Vec<String>> {
    Ok(client
        .simple_query(commands)
        .await?
        .into_iter()
        .filter_map(|m| match m {
            SimpleQueryMessage::Row(row) => row.get(0).map(str::to_owned),
            _ => None,
        })
        .collect())
}

async fn show(client: &impl GenericClient, command: &str) -> AppResult<String> {
    show_all(client, command)
        .await?
        .pop()
        .ok_or_else(|| AppError::UnsafeSession(format!("no value for {command}")))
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
        .batch_execute("SELECT pg_catalog.pg_advisory_unlock_all()")
        .await?;
    Ok(Some(AppError::UnsafeSession(
        "the statement took an advisory lock; it was released".into(),
    )))
}

async fn privilege_warnings(client: &mut Client) -> AppResult<Vec<SessionWarning>> {
    let tx = client.transaction().await?;
    tx.batch_execute(PINNED_SEARCH_PATH).await?;
    let row = tx.query_one(PRIVILEGES, &[]).await?;
    tx.rollback().await?;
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

/// Read-only path: a portal fetches at most `limit + 1` rows, so the server stops there instead of
/// producing (and sending) the whole result.
async fn fetch_portal(
    tx: &Transaction<'_>,
    statement: Statement,
    text: &str,
    limit: usize,
) -> AppResult<QueryResult> {
    let started = Instant::now();
    let prepared = tx.prepare(text).await?;
    let portal = tx.bind(&prepared, &[]).await?;
    let mut fetched = tx.query_portal(&portal, (limit + 1) as i32).await?;
    let truncated = fetched.len() > limit;
    fetched.truncate(limit);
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
async fn fetch_all(
    client: &Client,
    statement: Statement,
    text: &str,
    limit: usize,
) -> AppResult<QueryResult> {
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
        if rows.len() == limit {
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
