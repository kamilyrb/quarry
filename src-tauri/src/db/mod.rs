//! PostgreSQL sessions and query execution (ADR-0004, ADR-0010, ADR-0011): the PostgreSQL driver
//! behind `crate::driver` (ADR-0032).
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

pub mod edit;
pub mod estimate;
pub mod graph;
pub mod health;
pub mod metadata;
pub mod reread;
pub mod structure;
mod value;

use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use tokio_postgres::tls::MakeTlsConnect;

use futures_util::{StreamExt, pin_mut};
use postgres_native_tls::MakeTlsConnector;
use serde::Serialize;
use tokio::sync::Mutex;
use tokio_postgres::config::SslMode;
use tokio_postgres::types::ToSql;
use tokio_postgres::{
    CancelToken, Client, Config, GenericClient, NoTls, Row, SimpleQueryMessage, Transaction,
};

use crate::audit::{AuditEvent, WriteOutcome};
use crate::classifier::{self, ReadOnlyViolation, Statement, StatementKind};
use crate::domain::Connection;
use crate::driver::Capability;
use crate::error::{AppError, AppResult};
pub use edit::{ApplyResult, EditBatch, EditTarget};
pub use estimate::Estimate;
pub use graph::SchemaGraph;
pub use health::Health;
pub use metadata::{ColumnInfo, SchemaTree};
pub use reread::{ExportFormat, ExportSummary};
pub use structure::RelationDetails;
use value::Cell;

/// Everything optional is implemented for PostgreSQL (ADR-0032).
pub const CAPABILITIES: &[Capability] = &[
    Capability::ReadOnlyTransaction,
    Capability::Estimate,
    Capability::Health,
    Capability::GridEdit,
    Capability::Diagram,
    Capability::Structure,
    Capability::Paging,
    Capability::FullExport,
];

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
    /// RFC 3339 end of the current write unlock (prod only, ADR-0016); `None` when locked.
    pub unlocked_until: Option<String>,
    /// The SSH bastion this session goes through (ADR-0028), `None` for a direct connection.
    pub tunnel: Option<String>,
}

/// Durations a production write unlock may have (ADR-0016).
pub const UNLOCK_MINUTES: [u32; 3] = [5, 10, 30];

struct Unlock {
    id: u64,
    until: Instant,
    until_wall: chrono::DateTime<chrono::Utc>,
}

impl Unlock {
    /// Both clocks: `Instant` stops while the machine sleeps, the wall clock does not.
    fn active(&self) -> bool {
        Instant::now() < self.until && chrono::Utc::now() < self.until_wall
    }
}

/// Per-call options for [`Session::execute_with`].
#[derive(Default)]
pub struct ExecOptions<'a> {
    pub limit: Option<usize>,
    /// Must equal the database name for a write on an unlocked production session.
    pub confirmation: Option<&'a str>,
    /// Receives audit events for unlocked writes; an error before the write stops it (fail closed).
    pub audit: Option<&'a (dyn Fn(AuditEvent) -> AppResult<()> + Sync)>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Column {
    pub name: String,
    #[serde(rename = "type")]
    pub type_name: String,
    /// Source table and column number when the column is a plain table column (from the protocol's
    /// row description), for grid editing (ADR-0026). `None` for expressions.
    pub table_oid: Option<u32>,
    pub column_id: Option<i16>,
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
    /// Replaced whenever the client is (reconnect after an unlocked write).
    cancel: std::sync::Mutex<CancelToken>,
    /// Main connection settings, kept to reconnect; holds the password in memory only.
    config: Config,
    /// The connection as it was when the session opened: audit entries describe what was really used.
    conn: Connection,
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
    /// Only production sessions can be unlocked; writes there must confirm `database`.
    prod: bool,
    database: String,
    unlock: std::sync::Mutex<Option<Unlock>>,
    unlock_seq: AtomicU64,
    /// The bastion this session's connections go through (ADR-0028): each one runs its own
    /// `ssh -W`, which ends with it.
    route: Option<crate::tunnel::SshRoute>,
    /// The auth proxy this session's connections go through (ADR-0038); it ends with the session.
    proxy: Option<crate::proxy::Proxy>,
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

/// Largest CA file read; a certificate bundle is a few hundred kB at most.
const MAX_CA_BYTES: u64 = 2 * 1024 * 1024;

/// Verifies the server's certificate and host name. With `ca` (a PEM file, ADR-0029) only the CAs
/// in it are trusted, not the system's: a private CA (e.g. a cloud provider's) is pinned rather than
/// added to everything the system already trusts.
fn tls_connector(ca: Option<&str>) -> AppResult<native_tls::TlsConnector> {
    let mut builder = native_tls::TlsConnector::builder();
    if let Some(path) = ca.map(str::trim).filter(|p| !p.is_empty()) {
        let bad = |why: String| AppError::Invalid(format!("CA certificate file {path}: {why}"));
        let not_a_file = || bad("not a certificate file".into());
        // Checked before opening (a FIFO would block the open) and again on the opened handle, which
        // is what is read: a path swapped in between cannot bypass the type check or the size cap.
        if !std::fs::metadata(path)
            .map_err(|e| bad(e.to_string()))?
            .is_file()
        {
            return Err(not_a_file());
        }
        let file = std::fs::File::open(path).map_err(|e| bad(e.to_string()))?;
        if !file.metadata().map_err(|e| bad(e.to_string()))?.is_file() {
            return Err(not_a_file());
        }
        let mut raw = Vec::new();
        std::io::Read::read_to_end(&mut std::io::Read::take(file, MAX_CA_BYTES + 1), &mut raw)
            .map_err(|e| bad(e.to_string()))?;
        if raw.len() as u64 > MAX_CA_BYTES {
            return Err(not_a_file());
        }
        let pem = String::from_utf8(raw).map_err(|_| {
            bad(
                "not a PEM file (a DER .cer/.crt can be converted with `openssl x509 -inform der`)"
                    .into(),
            )
        })?;
        let certs = pem_certificates(&pem);
        if certs.is_empty() {
            return Err(bad("no PEM certificate found".into()));
        }
        for c in certs {
            let cert =
                native_tls::Certificate::from_pem(c.as_bytes()).map_err(|e| bad(e.to_string()))?;
            builder.add_root_certificate(cert);
        }
        builder.disable_built_in_roots(true);
    }
    builder
        .build()
        .map_err(|e| AppError::Invalid(format!("TLS setup failed: {e}")))
}

/// Every `BEGIN CERTIFICATE … END CERTIFICATE` block of a bundle (native-tls reads one at a time).
fn pem_certificates(pem: &str) -> Vec<&str> {
    const BEGIN: &str = "-----BEGIN CERTIFICATE-----";
    const END: &str = "-----END CERTIFICATE-----";
    let mut out = Vec::new();
    let mut rest = pem;
    while let Some(start) = rest.find(BEGIN) {
        let Some(end) = rest[start..].find(END) else {
            break;
        };
        let stop = start + end + END.len();
        out.push(&rest[start..stop]);
        rest = &rest[stop..];
    }
    out
}

#[cfg(test)]
mod tls_tests {
    use super::*;

    #[test]
    fn bundles_are_split_and_bad_files_refused() {
        let pem = "junk\n-----BEGIN CERTIFICATE-----\nAAA\n-----END CERTIFICATE-----\n\
                   -----BEGIN CERTIFICATE-----\nBBB\n-----END CERTIFICATE-----\n";
        assert_eq!(pem_certificates(pem).len(), 2);
        assert!(pem_certificates("no certs").is_empty());
        let dir = std::env::temp_dir().join(format!("quarry-ca-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let empty = dir.join("empty.pem");
        std::fs::write(&empty, "nothing").unwrap();
        assert!(tls_connector(Some(empty.to_str().unwrap())).is_err());
        assert!(tls_connector(Some(dir.join("missing.pem").to_str().unwrap())).is_err());
        assert!(
            tls_connector(Some(dir.to_str().unwrap())).is_err(),
            "a directory"
        );
        let big = dir.join("big.pem");
        std::fs::write(&big, vec![b'A'; MAX_CA_BYTES as usize + 1]).unwrap();
        assert!(
            tls_connector(Some(big.to_str().unwrap())).is_err(),
            "too big"
        );
        let der = dir.join("der.cer");
        std::fs::write(&der, [0x30, 0x82, 0xff, 0xfe]).unwrap();
        assert!(tls_connector(Some(der.to_str().unwrap())).is_err(), "DER");
        assert!(tls_connector(None).is_ok());
        std::fs::remove_dir_all(dir).ok();
    }
}

/// Directly, or over one `ssh -W` stream through the bastion (ADR-0028). A failure before the
/// server answered is reported with what ssh said (host key, authentication, unreachable).
async fn open_via(
    cfg: &Config,
    tls: &Tls,
    route: Option<&crate::tunnel::SshRoute>,
    host: &str,
) -> AppResult<Client> {
    let Some(route) = route else {
        return open_client(cfg, tls).await;
    };
    let stream = route.open()?;
    let messages = stream.messages();
    let connected = match tls {
        Tls::None => cfg.connect_raw(stream, NoTls).await.map(|(c, conn)| {
            tokio::spawn(async move {
                let _ = conn.await;
            });
            c
        }),
        Tls::Native(make) => {
            let tls = MakeTlsConnect::<crate::tunnel::SshStream>::make_tls_connect(
                &mut make.clone(),
                host,
            )
            .map_err(|e| AppError::Invalid(format!("TLS setup failed: {e}")))?;
            cfg.connect_raw(stream, tls).await.map(|(c, conn)| {
                tokio::spawn(async move {
                    let _ = conn.await;
                });
                c
            })
        }
    };
    match connected {
        Ok(c) => Ok(c),
        Err(e) if e.as_db_error().is_some() => Err(e.into()),
        Err(e) => {
            // Give ssh a moment to write why it stopped.
            tokio::time::sleep(Duration::from_millis(300)).await;
            Err(AppError::Tunnel(
                crate::tunnel::describe(&messages).unwrap_or_else(|| e.to_string()),
            ))
        }
    }
}

fn is_loopback(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

impl Session {
    /// A direct connection (tests; the app always goes through `connect_via`).
    #[cfg(test)]
    pub async fn connect(conn: &Connection, password: Option<&str>) -> AppResult<Session> {
        Self::connect_via(conn, password, None).await
    }

    /// `ssh`: the bastion to tunnel through (the group's, ADR-0028), or a direct connection.
    pub async fn connect_via(
        conn: &Connection,
        password: Option<&str>,
        ssh: Option<&str>,
    ) -> AppResult<Session> {
        let mode = if conn.opens_read_only() {
            Mode::ReadOnly
        } else {
            Mode::ReadWrite
        };
        // Through a tunnel the connection runs over `ssh -W` (no local port); `host` stays the
        // database's own name, which TLS verifies the certificate against. SSH only encrypts as far
        // as the bastion, so TLS stays required (ADR-0028).
        let route = ssh
            .map(|target| crate::tunnel::SshRoute::new(target, &conn.host, conn.port))
            .transpose()?;
        // An auth proxy is its own route to the database (ADR-0038): the app starts one for this
        // session and talks to it over a Unix socket only this user can reach. Which of the two
        // routes would apply is not guessed.
        if conn.proxy.is_some() && route.is_some() {
            return Err(AppError::Invalid(
                "this connection uses a database proxy, which cannot go through the group's SSH bastion; move it to a group without one".into(),
            ));
        }
        let proxy = match &conn.proxy {
            Some(setting) => {
                // Checked here and not only on save: the workspace file can be edited outside the
                // app, and `host` is what confirmations and the audit log show. A connection that
                // names one place and would go to another is not opened (db-safety-reviewer).
                if conn.host != setting.instance || conn.port != 5432 {
                    return Err(AppError::Invalid(
                        "this connection's host does not match its proxy instance; open its settings and save it again".into(),
                    ));
                }
                Some(crate::proxy::Proxy::start(setting).await?)
            }
            None => None,
        };
        let mut cfg = Config::new();
        match &proxy {
            #[cfg(unix)]
            Some(p) => cfg.host_path(p.socket_dir()).port(5432),
            _ => cfg.host(&conn.host).port(conn.port),
        };
        cfg.dbname(&conn.database)
            .user(&conn.user)
            .application_name("Quarry")
            .connect_timeout(CONNECT_TIMEOUT);
        if let Some(pw) = password {
            cfg.password(pw);
        }

        // Anything off the database's own machine needs TLS with a verified certificate (ADR-0011),
        // tunnelled or not; `localhost` behind a tunnel is the bastion itself.
        // The proxy encrypts and verifies the server itself; the socket to it never leaves this
        // machine.
        let tls = if proxy.is_some() || is_loopback(&conn.host) {
            Tls::None
        } else {
            cfg.ssl_mode(SslMode::Require);
            Tls::Native(MakeTlsConnector::new(tls_connector(
                conn.ca_cert.as_deref(),
            )?))
        };
        let mut client = match open_via(&cfg, &tls, route.as_ref(), &conn.host).await {
            Ok(client) => client,
            // The proxy accepts the socket and then fails to reach or sign in to the instance: what
            // it printed says why. A refusal by the database itself is reported as it is.
            Err(AppError::Db {
                message,
                sqlstate: None,
                ..
            }) if proxy.is_some() => {
                tokio::time::sleep(Duration::from_millis(300)).await;
                // Both: the proxy's last line is not always about this failure.
                let said = proxy.as_ref().and_then(|p| p.describe());
                return Err(AppError::Proxy(match said {
                    Some(said) => format!("{message} ({said})"),
                    None => message,
                }));
            }
            Err(e) => return Err(e),
        };
        let mut meta_config = cfg.clone();
        meta_config.application_name("Quarry (schema)");

        client.batch_execute(&session_setup(mode)).await?;
        let server_version = client.query_one("SHOW server_version", &[]).await?.get(0);
        let warnings = match mode {
            Mode::ReadOnly => privilege_warnings(&mut client).await?,
            Mode::ReadWrite => Vec::new(),
        };

        Ok(Session {
            mode,
            cancel: std::sync::Mutex::new(client.cancel_token()),
            client: Mutex::new(Some(client)),
            config: cfg,
            conn: conn.clone(),
            tls,
            running: AtomicBool::new(false),
            cancel_epoch: AtomicU64::new(0),
            meta_config,
            meta: Mutex::new(None),
            closed: AtomicBool::new(false),
            server_version,
            warnings,
            prod: conn.env == crate::domain::Environment::Prod,
            database: conn.database.clone(),
            unlock: std::sync::Mutex::new(None),
            unlock_seq: AtomicU64::new(0),
            route,
            proxy,
        })
    }

    pub fn info(&self, connection_id: &str) -> SessionInfo {
        SessionInfo {
            connection_id: connection_id.to_string(),
            mode: self.mode,
            server_version: self.server_version.clone(),
            encrypted: matches!(self.tls, Tls::Native(_)) || self.proxy.is_some(),
            warnings: self.warnings.clone(),
            unlocked_until: self
                .unlocked_until()
                .map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)),
            tunnel: self.route.as_ref().map(|r| r.target.clone()),
        }
    }

    fn unlock_state(&self) -> std::sync::MutexGuard<'_, Option<Unlock>> {
        self.unlock.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// End of the current unlock, or `None` (an expired unlock counts as locked).
    pub fn unlocked_until(&self) -> Option<chrono::DateTime<chrono::Utc>> {
        let state = self.unlock_state();
        state.as_ref().filter(|u| u.active()).map(|u| u.until_wall)
    }

    fn is_unlocked(&self) -> bool {
        self.unlocked_until().is_some()
    }

    /// Checks the rules for unlocking (ADR-0016) without changing anything.
    pub fn check_unlock(&self, minutes: u32, confirmation: &str) -> AppResult<()> {
        if self.mode != Mode::ReadOnly || !self.prod {
            return Err(AppError::Invalid(
                "write unlock is only for production connections; turn read-only off in the connection settings".into(),
            ));
        }
        if !UNLOCK_MINUTES.contains(&minutes) {
            return Err(AppError::Invalid(format!(
                "unlock for {UNLOCK_MINUTES:?} minutes only"
            )));
        }
        if confirmation != self.database {
            return Err(AppError::ConfirmationRequired(
                "type the database name to unlock writes".into(),
            ));
        }
        Ok(())
    }

    /// Starts an unlock (after [`Self::check_unlock`] and the audit entry). Returns its id for
    /// [`Self::expire`].
    pub fn start_unlock(&self, duration: Duration) -> u64 {
        let id = self.unlock_seq.fetch_add(1, Ordering::SeqCst) + 1;
        let until_wall =
            chrono::Utc::now() + chrono::Duration::from_std(duration).unwrap_or_default();
        *self.unlock_state() = Some(Unlock {
            id,
            until: Instant::now() + duration,
            until_wall,
        });
        id
    }

    /// Ends the unlock now. Returns whether one was active.
    pub fn lock_writes(&self) -> bool {
        let mut state = self.unlock_state();
        // An already expired unlock is left for its timer, so the audit log still gets `expired`.
        if state.as_ref().is_some_and(Unlock::active) {
            *state = None;
            return true;
        }
        false
    }

    #[cfg(test)]
    fn age_unlock_wall_clock(&self, by: Duration) {
        if let Some(u) = self.unlock_state().as_mut() {
            u.until_wall -= chrono::Duration::from_std(by).unwrap();
        }
    }

    /// Whether unlock `id` is still the one stored (expired or not).
    pub fn is_current_unlock(&self, id: u64) -> bool {
        self.unlock_state().as_ref().is_some_and(|u| u.id == id)
    }

    /// Whether the session gave up its connection (it broke); nothing more runs on it.
    pub async fn is_lost(&self) -> bool {
        self.client.lock().await.is_none()
    }

    pub fn connection(&self) -> &Connection {
        &self.conn
    }

    /// A fresh main connection with the session's normal setup.
    async fn reopen(&self) -> AppResult<Client> {
        let client = open_via(
            &self.config,
            &self.tls,
            self.route.as_ref(),
            &self.conn.host,
        )
        .await?;
        client.batch_execute(&session_setup(self.mode)).await?;
        *self.cancel.lock().unwrap_or_else(|e| e.into_inner()) = client.cancel_token();
        Ok(client)
    }

    /// Clears unlock `id` if it is still the current one (used when its time is up).
    pub fn expire(&self, id: u64) -> bool {
        let mut state = self.unlock_state();
        if state.as_ref().is_some_and(|u| u.id == id) {
            *state = None;
            return true;
        }
        false
    }

    /// Test shorthand for [`Self::execute_with_limit`] with the default limit.
    #[cfg(test)]
    pub async fn execute(&self, sql: &str) -> AppResult<QueryResult> {
        self.execute_with_limit(sql, ROW_LIMIT).await
    }

    /// [`Self::execute_with`] with only a row limit.
    #[cfg(test)]
    pub async fn execute_with_limit(&self, sql: &str, limit: usize) -> AppResult<QueryResult> {
        self.execute_with(
            sql,
            ExecOptions {
                limit: Some(limit),
                ..Default::default()
            },
        )
        .await
    }

    /// Classifies `sql`, applies the read-only rules and runs the single statement it contains,
    /// returning at most `limit` rows (clamped to 1..=[`MAX_ROW_LIMIT`]). On an unlocked production
    /// session a `write` / `ddl` statement runs in its own read-write transaction (ADR-0016).
    pub async fn execute_with(&self, sql: &str, opts: ExecOptions<'_>) -> AppResult<QueryResult> {
        let limit = opts.limit.unwrap_or(ROW_LIMIT).clamp(1, MAX_ROW_LIMIT);
        let parse = |sql| {
            classifier::classify(sql)
                .map_err(|classifier::ClassifyError::Parse(m)| AppError::Parse(m))
        };
        let statements = match self.mode {
            Mode::ReadOnly if self.is_unlocked() => {
                let all = parse(sql)?;
                if let [one] = all.as_slice()
                    && matches!(one.kind, StatementKind::Write | StatementKind::Ddl)
                {
                    reject_copy_stdio(one)?;
                    return self.unlocked_write(one.clone(), sql, limit, &opts).await;
                }
                // Reads, and everything that stays forbidden even when unlocked (tx-control, session).
                classifier::check_read_only(sql)?
            }
            Mode::ReadOnly => classifier::check_read_only(sql)?,
            Mode::ReadWrite => parse(sql)?,
        };
        let statement = match statements.as_slice() {
            [] => return Err(AppError::EmptyQuery),
            [one] => one.clone(),
            _ => return Err(AppError::MultipleStatements),
        };
        reject_copy_stdio(&statement)?;
        self.run_with_limit(statement, sql, limit, false).await
    }

    async fn unlocked_write(
        &self,
        statement: Statement,
        sql: &str,
        limit: usize,
        opts: &ExecOptions<'_>,
    ) -> AppResult<QueryResult> {
        if opts.confirmation != Some(self.database.as_str()) {
            return Err(AppError::ConfirmationRequired(
                "type the database name to run a write on production".into(),
            ));
        }
        let audit = opts
            .audit
            .ok_or_else(|| AppError::Audit("no audit log for a production write".into()))?;
        // Fail closed: no audit entry, no write.
        audit(AuditEvent::write(
            statement.text(sql),
            statement.kind,
            statement.sensitive,
        ))?;
        let result = self.run_with_limit(statement, sql, limit, true).await;
        let outcome = match &result {
            Ok(r) => AuditEvent::WriteResult {
                outcome: WriteOutcome::Committed,
                rows_affected: r.rows_affected,
                error: None,
            },
            Err(e) => AuditEvent::WriteResult {
                outcome: if matches!(e, AppError::CommitUnknown(_)) {
                    WriteOutcome::Unknown
                } else {
                    WriteOutcome::Failed
                },
                rows_affected: None,
                error: Some(e.to_string()),
            },
        };
        if let Err(e) = audit(outcome) {
            eprintln!("quarry: could not record the outcome of a production write: {e}");
        }
        result
    }

    /// Layers 3 and up on their own. Callers must have classified `statement` already; tests call this
    /// directly to prove the database rejects writes even when the classifier is bypassed.
    #[cfg(test)]
    async fn run(&self, statement: Statement, sql: &str) -> AppResult<QueryResult> {
        self.run_with_limit(statement, sql, ROW_LIMIT, false).await
    }

    /// `unlocked_write` runs `statement` read-write on a read-only (production) session; it is
    /// re-checked against the unlock after the session lock is taken.
    async fn run_with_limit(
        &self,
        statement: Statement,
        sql: &str,
        limit: usize,
        unlocked_write: bool,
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
        if unlocked_write {
            if !(self.mode == Mode::ReadOnly && self.is_unlocked()) {
                // The unlock ran out (or was locked) while this statement was waiting.
                return Err(AppError::ReadOnly(ReadOnlyViolation::NotRead {
                    kind: statement.kind,
                    start: statement.start,
                    end: statement.end,
                }));
            }
            let result = run_write_transaction(client, statement, &text, limit, &flags).await;
            // A "write" can also change the session (`set_config(..., false)`, `DO`, `PREPARE` via
            // `EXECUTE`, LISTEN, holdable cursors, advisory locks). Throw the connection away and start a
            // clean read-only one, so nothing outlives this statement (ADR-0016). Closing it also rolls
            // back a transaction that a failure left open.
            *guard = None;
            match self.reopen().await {
                Ok(fresh) => *guard = Some(fresh),
                Err(e) => eprintln!("quarry: could not reopen the session after a write: {e}"),
            }
            return result;
        }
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
                with_running(&flags, fetch_all(&*client, statement, &text, limit, false)).await
            }
        }
    }

    /// Runs one of our own catalog queries (never user SQL, so no classifier) on the metadata connection,
    /// inside a `READ ONLY` transaction with a pinned `search_path`, always rolled back.
    pub(super) async fn catalog_query(
        &self,
        sql: &'static str,
        params: &[&(dyn ToSql + Sync)],
    ) -> AppResult<Vec<Row>> {
        Ok(self
            .catalog_queries(&[sql], params)
            .await?
            .pop()
            .unwrap_or_default())
    }

    /// Several catalog queries with the same parameters in one `REPEATABLE READ` transaction, so
    /// they see the catalog at the same moment.
    pub(super) async fn catalog_queries(
        &self,
        queries: &[&'static str],
        params: &[&(dyn ToSql + Sync)],
    ) -> AppResult<Vec<Vec<Row>>> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(AppError::NotConnected);
        }
        let mut guard = self.meta.lock().await;
        if guard.as_ref().is_none_or(|c| c.is_closed()) {
            *guard = Some(self.open_meta().await?);
        }
        let client = guard.as_mut().expect("opened above");
        let result = async {
            let tx = client
                .build_transaction()
                .read_only(true)
                .isolation_level(tokio_postgres::IsolationLevel::RepeatableRead)
                .start()
                .await?;
            tx.batch_execute(&format!(
                "{PINNED_SEARCH_PATH}; SET LOCAL statement_timeout = '{CATALOG_STATEMENT_TIMEOUT}'; \
                 SET LOCAL lock_timeout = '{READ_ONLY_LOCK_TIMEOUT}'"
            ))
            .await?;
            let mut all = Vec::with_capacity(queries.len());
            for sql in queries {
                all.push(tx.query(*sql, params).await?);
            }
            tx.rollback().await?;
            Ok::<_, AppError>(all)
        }
        .await;
        // Unknown transaction state: drop the connection; the next catalog query opens a new one.
        if result.is_err() && client.batch_execute("ROLLBACK").await.is_err() {
            *guard = None;
        }
        result
    }

    async fn open_meta(&self) -> AppResult<Client> {
        let client = open_via(
            &self.meta_config,
            &self.tls,
            self.route.as_ref(),
            &self.conn.host,
        )
        .await?;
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
        let token = self
            .cancel
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        // Through a tunnel the cancel request takes its own ssh stream too.
        match (&self.route, &self.tls) {
            (None, Tls::None) => token.cancel_query(NoTls).await?,
            (None, Tls::Native(c)) => token.cancel_query(c.clone()).await?,
            (Some(route), Tls::None) => token.cancel_query_raw(route.open()?, NoTls).await?,
            (Some(route), Tls::Native(c)) => {
                let tls = MakeTlsConnect::<crate::tunnel::SshStream>::make_tls_connect(
                    &mut c.clone(),
                    &self.conn.host,
                )
                .map_err(|e| AppError::Invalid(format!("TLS setup failed: {e}")))?;
                token.cancel_query_raw(route.open()?, tls).await?
            }
        }
        Ok(())
    }
}

/// One statement in its own `READ WRITE` transaction (an unlocked production write, ADR-0016), with
/// the same timeouts and setting checks as reads, committed only if it succeeded.
async fn run_write_transaction(
    client: &mut Client,
    statement: Statement,
    text: &str,
    limit: usize,
    flags: &Flags<'_>,
) -> AppResult<QueryResult> {
    let tx = client.build_transaction().read_only(false).start().await?;
    tx.batch_execute(&format!(
        "SET LOCAL standard_conforming_strings = on; \
         SET LOCAL statement_timeout = '{READ_ONLY_STATEMENT_TIMEOUT}'; \
         SET LOCAL lock_timeout = '{READ_ONLY_LOCK_TIMEOUT}'"
    ))
    .await?;
    let user_path = show(&tx, "SHOW search_path").await?;
    tx.batch_execute(PINNED_SEARCH_PATH).await?;
    verify_settings(&tx, false).await?;
    tx.execute(
        "SELECT pg_catalog.set_config('search_path', $1, true)",
        &[&user_path],
    )
    .await?;
    let result = with_running(flags, fetch_all(&tx, statement, text, limit, true)).await?;
    tx.commit().await.map_err(|e| match e.as_db_error() {
        // The server answered: it rolled back (e.g. a deferred constraint).
        Some(_) => AppError::from(e),
        // No answer (connection lost): the commit may or may not have happened.
        None => AppError::CommitUnknown(e.to_string()),
    })?;
    Ok(result)
}

fn session_setup(mode: Mode) -> String {
    // Session-level defaults too, so a server or role default cannot leave them off.
    match mode {
        Mode::ReadOnly => format!(
            "SET standard_conforming_strings = on; SET default_transaction_read_only = on; \
             SET statement_timeout = '{READ_ONLY_STATEMENT_TIMEOUT}'; \
             SET lock_timeout = '{READ_ONLY_LOCK_TIMEOUT}'; \
             SET idle_in_transaction_session_timeout = '{READ_ONLY_IDLE_IN_TX_TIMEOUT}'"
        ),
        Mode::ReadWrite => "SET standard_conforming_strings = on".into(),
    }
}

fn reject_copy_stdio(statement: &Statement) -> AppResult<()> {
    if statement.copy_stdio {
        return Err(AppError::Invalid(
            "COPY … FROM STDIN / TO STDOUT is not supported in the console; use INSERT or SELECT"
                .into(),
        ));
    }
    Ok(())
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
            table_oid: c.table_oid(),
            column_id: c.column_id(),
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
/// `count_all` reads past `limit` (without keeping the rows) so `rows_affected` is exact; used for
/// production writes, whose real effect must be reported and audited.
async fn fetch_all(
    client: &impl GenericClient,
    statement: Statement,
    text: &str,
    limit: usize,
    count_all: bool,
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
            if count_all {
                continue;
            }
            break;
        }
        rows.push(cells(&row)?);
    }
    let explain = prepared.columns().len() == 1 && prepared.columns()[0].name() == "QUERY PLAN";
    let rows_affected = if (truncated && !count_all) || explain {
        // EXPLAIN ANALYZE reports plan lines, not the rows it changed.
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

impl Session {
    pub(crate) async fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        let _ = self.cancel().await;
    }
}

/// PostgreSQL behind the driver abstraction (ADR-0032). Only forwards: the behaviour lives in the
/// inherent methods above, which the PostgreSQL-only features also use.
impl crate::driver::Driver for Session {
    async fn connect(
        conn: &Connection,
        password: Option<&str>,
        ssh: Option<&str>,
    ) -> AppResult<Self> {
        Session::connect_via(conn, password, ssh).await
    }
    fn capabilities(&self) -> &'static [Capability] {
        CAPABILITIES
    }
    fn info(&self, connection_id: &str) -> SessionInfo {
        Session::info(self, connection_id)
    }
    fn connection(&self) -> &Connection {
        Session::connection(self)
    }
    async fn execute_with(&self, sql: &str, opts: ExecOptions<'_>) -> AppResult<QueryResult> {
        Session::execute_with(self, sql, opts).await
    }
    async fn cancel(&self) -> AppResult<()> {
        Session::cancel(self).await
    }
    async fn close(&self) {
        Session::close(self).await
    }
    async fn schema_tree(&self) -> AppResult<SchemaTree> {
        Session::schema_tree(self).await
    }
    async fn columns(&self, relation: u32) -> AppResult<Vec<ColumnInfo>> {
        Session::columns(self, relation).await
    }
    fn check_unlock(&self, minutes: u32, confirmation: &str) -> AppResult<()> {
        Session::check_unlock(self, minutes, confirmation)
    }
    fn start_unlock(&self, duration: Duration) -> u64 {
        Session::start_unlock(self, duration)
    }
    fn lock_writes(&self) -> bool {
        Session::lock_writes(self)
    }
    fn is_current_unlock(&self, id: u64) -> bool {
        Session::is_current_unlock(self, id)
    }
    fn unlocked_until(&self) -> Option<chrono::DateTime<chrono::Utc>> {
        Session::unlocked_until(self)
    }
    fn expire(&self, id: u64) -> bool {
        Session::expire(self, id)
    }
}

#[cfg(test)]
use std::sync::Arc;
#[cfg(test)]
type Sessions = crate::driver::Sessions<Session>;

#[cfg(test)]
pub(crate) mod tests;
