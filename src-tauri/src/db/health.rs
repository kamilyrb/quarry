//! Database health for the Insights view (ADR-0021): transaction ID wraparound, table maintenance
//! (vacuum / analyze), running vacuums and what holds back the xmin horizon. Fixed queries over the
//! statistics views and catalogs, on the read-only metadata connection, in one transaction.
//!
//! Nothing here takes a lock on a user table: sizes are `pg_class` estimates, not `pg_relation_size`.
//! No query text is returned (it can contain customer data).

use serde::Serialize;

use super::Session;
use crate::error::{AppError, AppResult};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Health {
    pub database: DatabaseHealth,
    pub tables: Vec<TableHealth>,
    pub vacuums: Vec<VacuumProgress>,
    /// Oldest first: sessions, prepared transactions and replication slots that keep vacuum from
    /// removing dead rows (and from freezing).
    pub xmin_holders: Vec<XminHolder>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseHealth {
    pub name: String,
    pub xid_age: i64,
    pub mxid_age: i64,
    pub freeze_max_age: i64,
    pub multixact_freeze_max_age: i64,
    pub autovacuum: bool,
    pub in_recovery: bool,
    /// Unix seconds.
    pub server_started: Option<f64>,
    pub stats_reset: Option<f64>,
    /// The role may read every session's details (`pg_read_all_stats`, part of `pg_monitor`).
    pub full_visibility: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TableHealth {
    pub oid: u32,
    pub schema: String,
    pub name: String,
    /// Planner estimates from `pg_class` (no lock, no scan).
    pub estimated_rows: f64,
    pub estimated_bytes: i64,
    pub live_rows: i64,
    pub dead_rows: i64,
    pub modified_since_analyze: i64,
    /// Unix seconds; `None` if never.
    pub last_vacuum: Option<f64>,
    pub last_autovacuum: Option<f64>,
    pub last_analyze: Option<f64>,
    pub last_autoanalyze: Option<f64>,
    pub vacuum_count: i64,
    pub autovacuum_count: i64,
    pub analyze_count: i64,
    pub autoanalyze_count: i64,
    /// Older of the table and its TOAST table.
    pub xid_age: i64,
    pub mxid_age: i64,
    /// Dead rows at which autovacuum starts on this table (settings and per-table overrides).
    pub vacuum_threshold: f64,
    /// Changed rows at which autoanalyze starts.
    pub analyze_threshold: f64,
    pub autovacuum_enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VacuumProgress {
    pub pid: i32,
    /// Qualified name, `None` if the table is not visible to us.
    pub table: Option<String>,
    pub phase: String,
    pub heap_blocks_total: i64,
    pub heap_blocks_scanned: i64,
    pub heap_blocks_vacuumed: i64,
    pub index_passes: i64,
    pub autovacuum: bool,
    pub running_seconds: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct XminHolder {
    /// `session`, `prepared` or `slot`.
    pub kind: &'static str,
    /// Session: pid; prepared transaction: gid; slot: slot name.
    pub id: String,
    pub age: i64,
    /// Session: state (`active`, `idle in transaction`, …); slot: `active` / `inactive`.
    pub state: Option<String>,
    pub user: Option<String>,
    pub application: Option<String>,
    /// Session: transaction start; prepared: prepare time. Unix seconds.
    pub since: Option<f64>,
}

const DATABASE: &str = "\
    SELECT d.datname, age(d.datfrozenxid)::int8, mxid_age(d.datminmxid)::int8, \
      current_setting('autovacuum_freeze_max_age')::int8, \
      current_setting('autovacuum_multixact_freeze_max_age')::int8, \
      current_setting('autovacuum') = 'on', pg_is_in_recovery(), \
      extract(epoch FROM pg_postmaster_start_time())::float8, \
      (SELECT extract(epoch FROM s.stats_reset)::float8 FROM pg_stat_database s WHERE s.datid = d.oid), \
      pg_has_role(current_user, 'pg_read_all_stats', 'member') \
        OR (SELECT r.rolsuper FROM pg_roles r WHERE r.rolname = current_user) \
    FROM pg_database d WHERE d.datname = current_database()";

/// Per-table autovacuum thresholds follow PostgreSQL's formula, with `reloptions` overrides:
/// threshold + scale_factor * reltuples.
const TABLES: &str = "\
    WITH opts AS ( \
      SELECT c.oid, \
        (SELECT o.option_value FROM pg_options_to_table(c.reloptions) o WHERE o.option_name = 'autovacuum_enabled') AS enabled, \
        coalesce((SELECT o.option_value::float8 FROM pg_options_to_table(c.reloptions) o WHERE o.option_name = 'autovacuum_vacuum_threshold'), \
                 current_setting('autovacuum_vacuum_threshold')::float8) AS vt, \
        coalesce((SELECT o.option_value::float8 FROM pg_options_to_table(c.reloptions) o WHERE o.option_name = 'autovacuum_vacuum_scale_factor'), \
                 current_setting('autovacuum_vacuum_scale_factor')::float8) AS vsf, \
        coalesce((SELECT o.option_value::float8 FROM pg_options_to_table(c.reloptions) o WHERE o.option_name = 'autovacuum_analyze_threshold'), \
                 current_setting('autovacuum_analyze_threshold')::float8) AS at, \
        coalesce((SELECT o.option_value::float8 FROM pg_options_to_table(c.reloptions) o WHERE o.option_name = 'autovacuum_analyze_scale_factor'), \
                 current_setting('autovacuum_analyze_scale_factor')::float8) AS asf \
      FROM pg_class c WHERE c.relkind IN ('r', 'm', 'p') \
    ) \
    SELECT s.relid, s.schemaname, s.relname, greatest(c.reltuples, 0)::float8, \
      c.relpages::int8 * current_setting('block_size')::int8, \
      s.n_live_tup, s.n_dead_tup, s.n_mod_since_analyze, \
      extract(epoch FROM s.last_vacuum)::float8, extract(epoch FROM s.last_autovacuum)::float8, \
      extract(epoch FROM s.last_analyze)::float8, extract(epoch FROM s.last_autoanalyze)::float8, \
      s.vacuum_count, s.autovacuum_count, s.analyze_count, s.autoanalyze_count, \
      CASE WHEN c.relkind = 'p' THEN 0 ELSE greatest(age(c.relfrozenxid), coalesce(age(t.relfrozenxid), 0))::int8 END, \
      CASE WHEN c.relkind = 'p' THEN 0 ELSE greatest(mxid_age(c.relminmxid), coalesce(mxid_age(t.relminmxid), 0))::int8 END, \
      o.vt + o.vsf * greatest(c.reltuples, 0), o.at + o.asf * greatest(c.reltuples, 0), \
      coalesce(lower(o.enabled) NOT IN ('false', 'off', 'no', '0'), true) \
    FROM pg_stat_user_tables s JOIN pg_class c ON c.oid = s.relid JOIN opts o ON o.oid = c.oid \
      LEFT JOIN pg_class t ON t.oid = c.reltoastrelid \
    ORDER BY s.schemaname, s.relname";

const VACUUMS: &str = "\
    SELECT p.pid, \
      (SELECT quote_ident(n.nspname) || '.' || quote_ident(c.relname) FROM pg_class c \
       JOIN pg_namespace n ON n.oid = c.relnamespace WHERE c.oid = p.relid), \
      p.phase, p.heap_blks_total, p.heap_blks_scanned, p.heap_blks_vacuumed, p.index_vacuum_count, \
      coalesce(a.backend_type = 'autovacuum worker', false), \
      extract(epoch FROM now() - a.xact_start)::float8 \
    FROM pg_stat_progress_vacuum p LEFT JOIN pg_stat_activity a ON a.pid = p.pid \
    WHERE p.datname = current_database() ORDER BY a.xact_start";

/// The oldest few of each kind; our own metadata session is left out. A session that has written and
/// sits idle in a READ COMMITTED transaction has no `backend_xmin`, only a `backend_xid`, and is the
/// most common culprit; a walsender's `backend_xmin` is a standby's `hot_standby_feedback`.
const XMIN_HOLDERS: &str = "\
    (SELECT 'session', a.pid::text, \
       greatest(coalesce(age(a.backend_xmin), 0), coalesce(age(a.backend_xid), 0))::int8, \
       CASE WHEN a.backend_type = 'walsender' THEN 'walsender' ELSE a.state END, a.usename::text, a.application_name, \
       extract(epoch FROM coalesce(a.xact_start, a.backend_start))::float8 \
     FROM pg_stat_activity a \
     WHERE (a.backend_xmin IS NOT NULL OR a.backend_xid IS NOT NULL) AND a.pid <> pg_backend_pid() \
       AND (a.datname = current_database() OR a.backend_type = 'walsender') \
     ORDER BY 3 DESC LIMIT 5) \
    UNION ALL \
    (SELECT 'prepared', p.gid, age(p.transaction)::int8, NULL, p.owner::text, NULL, extract(epoch FROM p.prepared)::float8 \
     FROM pg_prepared_xacts p ORDER BY age(p.transaction) DESC LIMIT 5) \
    UNION ALL \
    (SELECT 'slot', s.slot_name::text, greatest(coalesce(age(s.xmin), 0), coalesce(age(s.catalog_xmin), 0))::int8, \
       CASE WHEN s.active THEN 'active' ELSE 'inactive' END, NULL, s.slot_type, NULL \
     FROM pg_replication_slots s WHERE s.xmin IS NOT NULL OR s.catalog_xmin IS NOT NULL \
     ORDER BY 3 DESC LIMIT 5)";

impl Session {
    pub async fn health(&self) -> AppResult<Health> {
        let mut results = self
            .catalog_queries(&[DATABASE, TABLES, VACUUMS, XMIN_HOLDERS], &[])
            .await?
            .into_iter();
        let mut next = || results.next().unwrap_or_default();
        let db = next();
        let r = db
            .first()
            .ok_or_else(|| AppError::Invalid("the database is not visible".into()))?;
        let database = (|| {
            Some(DatabaseHealth {
                name: r.try_get(0).ok()?,
                xid_age: r.try_get(1).ok()?,
                mxid_age: r.try_get(2).ok()?,
                freeze_max_age: r.try_get(3).ok()?,
                multixact_freeze_max_age: r.try_get(4).ok()?,
                autovacuum: r.try_get(5).ok()?,
                in_recovery: r.try_get(6).ok()?,
                server_started: r.try_get(7).ok()?,
                stats_reset: r.try_get(8).ok()?,
                full_visibility: r.try_get::<_, Option<bool>>(9).ok()?.unwrap_or(false),
            })
        })()
        .ok_or_else(|| AppError::Invalid("unexpected database statistics".into()))?;
        // Rows are read with try_get and skipped if odd (see metadata.rs): a table dropped mid-read.
        let tables = next()
            .iter()
            .filter_map(|r| {
                Some(TableHealth {
                    oid: r.try_get(0).ok()?,
                    schema: r.try_get(1).ok()?,
                    name: r.try_get(2).ok()?,
                    estimated_rows: r.try_get(3).ok()?,
                    estimated_bytes: r.try_get(4).ok()?,
                    live_rows: r.try_get(5).ok()?,
                    dead_rows: r.try_get(6).ok()?,
                    modified_since_analyze: r.try_get(7).ok()?,
                    last_vacuum: r.try_get(8).ok()?,
                    last_autovacuum: r.try_get(9).ok()?,
                    last_analyze: r.try_get(10).ok()?,
                    last_autoanalyze: r.try_get(11).ok()?,
                    vacuum_count: r.try_get(12).ok()?,
                    autovacuum_count: r.try_get(13).ok()?,
                    analyze_count: r.try_get(14).ok()?,
                    autoanalyze_count: r.try_get(15).ok()?,
                    xid_age: r.try_get(16).ok()?,
                    mxid_age: r.try_get(17).ok()?,
                    vacuum_threshold: r.try_get(18).ok()?,
                    analyze_threshold: r.try_get(19).ok()?,
                    autovacuum_enabled: r.try_get(20).ok()?,
                })
            })
            .collect();
        let vacuums = next()
            .iter()
            .filter_map(|r| {
                Some(VacuumProgress {
                    pid: r.try_get(0).ok()?,
                    table: r.try_get(1).ok()?,
                    phase: r.try_get(2).ok()?,
                    heap_blocks_total: r.try_get(3).ok()?,
                    heap_blocks_scanned: r.try_get(4).ok()?,
                    heap_blocks_vacuumed: r.try_get(5).ok()?,
                    index_passes: r.try_get(6).ok()?,
                    autovacuum: r.try_get(7).ok()?,
                    running_seconds: r.try_get(8).ok()?,
                })
            })
            .collect();
        let mut xmin_holders: Vec<XminHolder> = next()
            .iter()
            .filter_map(|r| {
                Some(XminHolder {
                    kind: match r.try_get::<_, String>(0).ok()?.as_str() {
                        "session" => "session",
                        "prepared" => "prepared",
                        _ => "slot",
                    },
                    id: r.try_get(1).ok()?,
                    age: r.try_get(2).ok()?,
                    state: r.try_get(3).ok()?,
                    user: r.try_get(4).ok()?,
                    application: r.try_get(5).ok()?,
                    since: r.try_get(6).ok()?,
                })
            })
            .collect();
        xmin_holders.sort_by_key(|h| std::cmp::Reverse(h.age));
        Ok(Health {
            database,
            tables,
            vacuums,
            xmin_holders,
        })
    }
}
