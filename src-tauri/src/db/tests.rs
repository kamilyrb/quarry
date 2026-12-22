//! Integration tests against a real PostgreSQL. They run only when `QUARRY_TEST_PG` is set, e.g.
//! `QUARRY_TEST_PG=postgres://postgres:secret@localhost:55432/postgres cargo test db::`.
//! Use a throwaway server: the read-write tests create temporary tables.

use serde_json::{Value, json};

use super::*;
use crate::classifier::Risk;
use crate::domain::Environment;

pub(crate) fn target() -> Option<(Connection, String)> {
    let url = std::env::var("QUARRY_TEST_PG").ok()?;
    let rest = url.strip_prefix("postgres://").expect("postgres:// URL");
    let (auth, rest) = rest.split_once('@').expect("user:password@");
    let (user, password) = auth.split_once(':').expect("user:password");
    let (hostport, database) = rest.split_once('/').expect("/database");
    let (host, port) = hostport.split_once(':').expect("host:port");
    let conn = Connection {
        id: "test".into(),
        name: "test".into(),
        group: "g".into(),
        engine: Default::default(),
        env: Environment::Dev,
        host: host.into(),
        port: port.parse().unwrap(),
        database: database.into(),
        user: user.into(),
        read_only: false,
        ca_cert: None,
        ai_access: Default::default(),
        proxy: None,
    };
    Some((conn, password.into()))
}

async fn open(env: Environment, read_only: bool) -> Option<Session> {
    let Some((mut conn, password)) = target() else {
        eprintln!("QUARRY_TEST_PG not set, skipping");
        return None;
    };
    conn.env = env;
    conn.read_only = read_only;
    Some(
        Session::connect(&conn, Some(&password))
            .await
            .expect("connect"),
    )
}

/// Pretends the classifier said "read", to test the database layer on its own.
fn as_read(sql: &str) -> Statement {
    Statement {
        kind: StatementKind::Read,
        risks: vec![],
        start: 0,
        end: sql.len(),
        functions: vec![],
        operators: vec![],
        relations: vec![],
        types: vec![],
        copy_stdio: false,
        sensitive: false,
    }
}

/// Tests that create and drop schemas run one at a time: a catalog read in one of them could
/// otherwise meet an object another one is dropping ("cache lookup failed"). Tests that a planted
/// object would break take it too.
static SCHEMA_DDL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn scalar(s: &Session, sql: &str) -> Value {
    let r = s
        .execute(sql)
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"));
    r.rows[0][0].clone()
}

fn sqlstate(e: AppError) -> String {
    match e {
        AppError::Db {
            sqlstate: Some(code),
            ..
        } => code,
        other => panic!("expected a database error, got {other:?}"),
    }
}

#[tokio::test]
async fn prod_opens_read_only_even_without_flag() {
    let Some(s) = open(Environment::Prod, false).await else {
        return;
    };
    assert_eq!(s.info("x").mode, Mode::ReadOnly);
    assert_eq!(
        scalar(&s, "SHOW default_transaction_read_only").await,
        json!("on")
    );
    assert_eq!(scalar(&s, "SHOW statement_timeout").await, json!("5min"));
    let info = s.info("x");
    assert!(!info.server_version.is_empty());
    assert!(!info.encrypted, "loopback connections are not encrypted");
    assert_eq!(scalar(&s, "SHOW lock_timeout").await, json!("5s"));
}

#[tokio::test]
async fn read_only_rejects_writes_in_classifier() {
    let Some(s) = open(Environment::Prod, false).await else {
        return;
    };
    for sql in [
        "CREATE TABLE t (a int)",
        "SET default_transaction_read_only = off",
        "SELECT nextval('s')",
        "COMMIT",
    ] {
        assert!(
            matches!(s.execute(sql).await, Err(AppError::ReadOnly(_))),
            "{sql}"
        );
    }
}

#[tokio::test]
async fn read_only_database_layer_blocks_writes_when_classifier_is_bypassed() {
    let Some(s) = open(Environment::Prod, false).await else {
        return;
    };
    for sql in [
        "CREATE TABLE quarry_bypass (a int)",
        "CREATE TEMP TABLE quarry_bypass (a int)",
        "CREATE SEQUENCE quarry_bypass_seq",
    ] {
        let err = s.run(as_read(sql), sql).await.unwrap_err();
        assert_eq!(sqlstate(err), "25006", "{sql}"); // read_only_sql_transaction
    }
    // The session is still usable afterwards.
    assert_eq!(scalar(&s, "SELECT 1").await, json!(1));
}

#[tokio::test]
async fn read_only_session_changes_are_rolled_back() {
    let Some(s) = open(Environment::Prod, false).await else {
        return;
    };
    for (setting, value) in [
        ("default_transaction_read_only", "off"),
        ("standard_conforming_strings", "off"),
        ("statement_timeout", "0"),
    ] {
        let sql = format!("SELECT set_config('{setting}', '{value}', false)");
        s.run(as_read(&sql), &sql).await.unwrap();
        let shown = scalar(&s, &format!("SHOW {setting}")).await;
        assert_ne!(shown, json!(value), "{setting} survived the rollback");
    }
}

#[tokio::test]
async fn read_write_forces_standard_conforming_strings() {
    let Some(s) = open(Environment::Dev, false).await else {
        return;
    };
    assert_eq!(s.info("x").mode, Mode::ReadWrite);
    s.execute("SET standard_conforming_strings = off")
        .await
        .unwrap();
    // With the setting off, the server would read `\'` as an escaped quote; we force it back on.
    assert_eq!(scalar(&s, r"SELECT 'a\'").await, json!(r"a\"));
}

#[tokio::test]
async fn read_write_runs_writes_and_reports_rows() {
    let Some(s) = open(Environment::Local, false).await else {
        return;
    };
    s.execute("CREATE TEMP TABLE w (id int primary key, name text)")
        .await
        .unwrap();
    let ins = s
        .execute("INSERT INTO w VALUES (1, 'a'), (2, 'b')")
        .await
        .unwrap();
    assert_eq!(ins.rows_affected, Some(2));
    assert_eq!(ins.statement.kind, StatementKind::Write);
    let del = s.execute("DELETE FROM w").await.unwrap();
    assert_eq!(del.rows_affected, Some(2));
    assert_eq!(del.statement.risks, vec![Risk::DeleteWithoutWhere]);
}

#[tokio::test]
async fn read_write_can_roll_back_an_aborted_transaction() {
    let Some(s) = open(Environment::Dev, false).await else {
        return;
    };
    s.execute("BEGIN").await.unwrap();
    assert_eq!(
        sqlstate(s.execute("SELECT 1/0").await.unwrap_err()),
        "22012"
    );
    s.execute("ROLLBACK").await.unwrap();
    assert_eq!(scalar(&s, "SELECT 1").await, json!(1));
}

#[tokio::test]
async fn opt_in_read_only_on_dev() {
    let Some(s) = open(Environment::Dev, true).await else {
        return;
    };
    assert_eq!(s.info("x").mode, Mode::ReadOnly);
    assert!(matches!(
        s.execute("CREATE TEMP TABLE x (a int)").await,
        Err(AppError::ReadOnly(_))
    ));
}

#[tokio::test]
async fn one_statement_at_a_time() {
    let Some(s) = open(Environment::Dev, false).await else {
        return;
    };
    assert!(matches!(
        s.execute("SELECT 1; SELECT 2").await,
        Err(AppError::MultipleStatements)
    ));
    assert!(matches!(
        s.execute("  -- nothing\n").await,
        Err(AppError::EmptyQuery)
    ));
    assert!(matches!(
        s.execute("SELEC 1").await,
        Err(AppError::Parse(_))
    ));
}

#[tokio::test]
async fn row_limit_truncates() {
    let Some(s) = open(Environment::Prod, false).await else {
        return;
    };
    let r = s
        .execute("SELECT g FROM generate_series(1, 1500) g")
        .await
        .unwrap();
    assert_eq!(r.rows.len(), ROW_LIMIT);
    assert!(r.truncated);
    assert_eq!(r.rows_affected, None);
    let r = s
        .execute("SELECT g FROM generate_series(1, 10) g")
        .await
        .unwrap();
    assert!(!r.truncated);
    assert_eq!(r.rows_affected, Some(10));
    assert_eq!(r.columns[0].name, "g");
    assert_eq!(r.columns[0].type_name, "int4");
}

#[tokio::test]
async fn server_errors_carry_sqlstate_and_position() {
    let Some(s) = open(Environment::Prod, false).await else {
        return;
    };
    match s.execute("SELECT no_such_column FROM pg_class").await {
        Err(AppError::Db {
            sqlstate, position, ..
        }) => {
            assert_eq!(sqlstate.as_deref(), Some("42703"));
            assert_eq!(position, Some(8));
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn cancel_stops_a_running_query() {
    let Some(s) = open(Environment::Prod, false).await else {
        return;
    };
    let s = Arc::new(s);
    let runner = {
        let s = s.clone();
        tokio::spawn(async move { s.execute("SELECT pg_sleep(30)").await })
    };
    tokio::time::sleep(Duration::from_millis(300)).await;
    s.cancel().await.unwrap();
    let err = tokio::time::timeout(Duration::from_secs(5), runner)
        .await
        .unwrap()
        .unwrap()
        .unwrap_err();
    assert_eq!(sqlstate(err), "57014"); // query_canceled
    assert_eq!(scalar(&s, "SELECT 1").await, json!(1));
}

#[tokio::test]
async fn decodes_common_types() {
    let Some(s) = open(Environment::Prod, false).await else {
        return;
    };
    for (expr, expected) in [
        ("true", json!(true)),
        ("42::int2", json!(42)),
        ("9007199254740993::int8", json!("9007199254740993")),
        ("1.5::float8", json!(1.5)),
        ("'NaN'::float8", json!("NaN")),
        ("'-123.4500'::numeric", json!("-123.4500")),
        ("0.001::numeric", json!("0.001")),
        (
            "100000000000000000000.5::numeric",
            json!("100000000000000000000.5"),
        ),
        ("12345.678::numeric(10,1)", json!("12345.7")),
        ("0::numeric", json!("0")),
        ("'NaN'::numeric", json!("NaN")),
        ("'héllo'::text", json!("héllo")),
        ("'x'::char(3)", json!("x  ")),
        ("'{\"a\": [1, 2]}'::jsonb", json!("{\"a\": [1, 2]}")),
        ("'{\"a\":1}'::json", json!("{\"a\":1}")),
        (
            "'a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11'::uuid",
            json!("a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11"),
        ),
        ("'\\xdeadbeef'::bytea", json!("\\xdeadbeef")),
        ("'2026-10-24'::date", json!("2026-10-24")),
        ("'infinity'::date", json!("infinity")),
        ("'13:45:01.5'::time", json!("13:45:01.500")),
        (
            "'2026-10-24 13:45:01'::timestamp",
            json!("2026-10-24 13:45:01"),
        ),
        (
            "'2026-10-24 13:45:01+03'::timestamptz",
            json!("2026-10-24 10:45:01+00"),
        ),
        (
            "'1 year 2 mons 3 days 04:05:06.5'::interval",
            json!("1 year 2 mons 3 days 04:05:06.5"),
        ),
        ("'-1 day'::interval", json!("-1 day")),
        ("'192.168.1.0/24'::cidr", json!("192.168.1.0/24")),
        ("ARRAY[1, NULL, 3]", json!([1, null, 3])),
        ("ARRAY[['a','b'],['c','d']]", json!(["a", "b", "c", "d"])),
        ("NULL::text", json!(null)),
        ("'pg_class'::regclass", json!(1259)),
        ("point(1, 2)", json!("<point>")),
    ] {
        assert_eq!(
            scalar(&s, &format!("SELECT {expr}")).await,
            expected,
            "{expr}"
        );
    }
}

#[tokio::test]
async fn read_only_reports_dangerous_privileges() {
    let Some(s) = open(Environment::Prod, false).await else {
        return;
    };
    // The test server's `postgres` role is a superuser.
    assert!(s.info("x").warnings.contains(&SessionWarning::Superuser));
    let Some(rw) = open(Environment::Dev, false).await else {
        return;
    };
    assert!(rw.info("x").warnings.is_empty());
}

#[tokio::test]
async fn read_only_rejects_volatile_user_functions_and_operators() {
    let Some(rw) = open(Environment::Dev, false).await else {
        return;
    };
    let Some(ro) = open(Environment::Prod, false).await else {
        return;
    };
    for sql in [
        "CREATE OR REPLACE FUNCTION quarry_kill(p int) RETURNS bool LANGUAGE sql VOLATILE \
         AS $$ SELECT pg_terminate_backend(p) $$",
        "CREATE OR REPLACE FUNCTION quarry_double(p int) RETURNS int LANGUAGE sql IMMUTABLE AS $$ SELECT p * 2 $$",
        "CREATE OR REPLACE FUNCTION quarry_kill_op(a int, b int) RETURNS bool LANGUAGE sql VOLATILE \
         AS $$ SELECT pg_terminate_backend(a) $$",
        "DROP OPERATOR IF EXISTS ~~~ (int, int)",
        "CREATE OPERATOR ~~~ (LEFTARG = int, RIGHTARG = int, FUNCTION = quarry_kill_op)",
    ] {
        rw.execute(sql)
            .await
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
    }
    let checks = async {
        for sql in [
            "SELECT quarry_kill(0)",
            "SELECT public.quarry_kill(0)",
            "SELECT 1 FROM pg_class WHERE quarry_kill(0)",
            "SELECT 0 ~~~ 0",
        ] {
            match ro.execute(sql).await {
                Err(AppError::VolatileFunction(name)) => assert!(
                    name.contains("quarry_kill") || name.contains("~~~"),
                    "{name}"
                ),
                other => panic!("{sql}: {other:?}"),
            }
        }
        // Immutable and stable functions are fine, and so are volatile built-ins not on the denylist.
        assert_eq!(scalar(&ro, "SELECT quarry_double(21)").await, json!(42));
        assert_eq!(scalar(&ro, "SELECT random() < 2").await, json!(true));
    };
    checks.await;
    rw.execute("DROP OPERATOR ~~~ (int, int)").await.unwrap();
    for f in [
        "quarry_kill(int)",
        "quarry_double(int)",
        "quarry_kill_op(int, int)",
    ] {
        rw.execute(&format!("DROP FUNCTION {f}")).await.unwrap();
    }
}

#[tokio::test]
async fn advisory_locks_do_not_survive() {
    let Some(s) = open(Environment::Prod, false).await else {
        return;
    };
    let sql = "SELECT pg_advisory_lock(4242)";
    assert!(matches!(
        s.run(as_read(sql), sql).await,
        Err(AppError::UnsafeSession(_))
    ));
    let count =
        "SELECT count(*) FROM pg_locks WHERE locktype = 'advisory' AND pid = pg_backend_pid()";
    assert_eq!(
        s.run(as_read(count), count).await.unwrap().rows[0][0],
        json!("0")
    );
}

#[tokio::test]
async fn cancel_races_never_leave_an_aborted_transaction() {
    let Some(s) = open(Environment::Prod, false).await else {
        return;
    };
    let s = Arc::new(s);
    for _ in 0..100 {
        let runner = {
            let s = s.clone();
            tokio::spawn(async move { s.execute("SELECT 1").await })
        };
        let _ = s.cancel().await;
        let _ = runner.await.unwrap();
    }
    // Either the session is healthy, or it was closed on purpose; never stuck in a failed transaction.
    match s.execute("SELECT 1").await {
        Ok(r) => assert_eq!(r.rows[0][0], json!(1)),
        Err(AppError::NotConnected) => {}
        Err(e) => panic!("{e:?}"),
    }
}

#[tokio::test]
async fn read_only_row_limit_stops_the_server_early() {
    let Some(s) = open(Environment::Prod, false).await else {
        return;
    };
    // 1 ms per row: fetching all 5000 rows would take ~5 s, the portal stops after 1001.
    let started = Instant::now();
    let r = s
        .execute("SELECT pg_sleep(0.001) FROM generate_series(1, 5000)")
        .await
        .unwrap();
    assert!(r.truncated);
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "{:?}",
        started.elapsed()
    );
}

#[tokio::test]
async fn disconnect_cancels_the_running_query() {
    let Some(s) = open(Environment::Prod, false).await else {
        return;
    };
    let sessions = Sessions::default();
    let s = sessions.insert("c".into(), 0, s).await.unwrap().0;
    let runner = tokio::spawn(async move { s.execute("SELECT pg_sleep(30)").await });
    tokio::time::sleep(Duration::from_millis(300)).await;
    sessions.close("c").await;
    let err = tokio::time::timeout(Duration::from_secs(5), runner)
        .await
        .unwrap()
        .unwrap()
        .unwrap_err();
    assert_eq!(sqlstate(err), "57014");
    assert!(matches!(
        sessions.get("c").await,
        Err(AppError::NotConnected)
    ));
}

#[tokio::test]
async fn close_stops_queued_statements() {
    let Some(s) = open(Environment::Dev, false).await else {
        return;
    };
    let sessions = Sessions::default();
    let s = sessions.insert("c".into(), 0, s).await.unwrap().0;
    let first = {
        let s = s.clone();
        tokio::spawn(async move { s.execute("SELECT pg_sleep(2)").await })
    };
    tokio::time::sleep(Duration::from_millis(200)).await;
    let queued = {
        let s = s.clone();
        tokio::spawn(async move { s.execute("SELECT 1").await })
    };
    tokio::time::sleep(Duration::from_millis(100)).await;
    sessions.close("c").await;
    assert!(first.await.unwrap().is_err());
    assert!(matches!(queued.await.unwrap(), Err(AppError::NotConnected)));
    assert!(matches!(
        s.execute("SELECT 1").await,
        Err(AppError::NotConnected)
    ));
}

#[tokio::test]
async fn connect_racing_a_save_is_not_installed() {
    let Some(s) = open(Environment::Dev, false).await else {
        return;
    };
    let sessions = Sessions::default();
    let generation = sessions.generation("c").await;
    sessions.close("c").await; // what upsert_connection does while the connect is in flight
    assert!(matches!(
        sessions.insert("c".into(), generation, s).await,
        Err(AppError::UnsafeSession(_))
    ));
    assert!(matches!(
        sessions.get("c").await,
        Err(AppError::NotConnected)
    ));
}

#[tokio::test]
async fn read_only_rejects_hidden_user_code() {
    let _ddl = SCHEMA_DDL.lock().await;
    let Some(rw) = open(Environment::Dev, false).await else {
        return;
    };
    let Some(ro) = open(Environment::Prod, false).await else {
        return;
    };
    let setup = [
        "CREATE SCHEMA quarry_t",
        "CREATE FUNCTION quarry_t.vol() RETURNS int LANGUAGE sql VOLATILE AS $$ SELECT 1 $$",
        "CREATE TABLE quarry_t.t (a int)",
        "CREATE FUNCTION quarry_t.attr(quarry_t.t) RETURNS int LANGUAGE sql VOLATILE AS $$ SELECT 1 $$",
        "CREATE TYPE quarry_t.ty AS (a int)",
        "CREATE FUNCTION quarry_t.to_ty(int) RETURNS quarry_t.ty LANGUAGE sql VOLATILE AS $$ SELECT ROW($1)::quarry_t.ty $$",
        "CREATE CAST (int AS quarry_t.ty) WITH FUNCTION quarry_t.to_ty(int)",
        "CREATE DOMAIN quarry_t.dom AS int CHECK (VALUE > quarry_t.vol() - 100)",
        "CREATE FUNCTION quarry_t.vol_eq(int, text) RETURNS bool LANGUAGE sql VOLATILE AS $$ SELECT true $$",
        "CREATE OPERATOR quarry_t.= (LEFTARG = int, RIGHTARG = text, FUNCTION = quarry_t.vol_eq)",
        "CREATE FUNCTION quarry_t.sfunc(int, int) RETURNS int LANGUAGE sql VOLATILE AS $$ SELECT 1 $$",
        "CREATE AGGREGATE quarry_t.agg(int) (SFUNC = quarry_t.sfunc, STYPE = int)",
        "CREATE FUNCTION pg_catalog.quarry_cat() RETURNS int LANGUAGE sql VOLATILE AS $$ SELECT 1 $$",
    ];
    for sql in setup {
        rw.execute(sql)
            .await
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
    }
    let checks = async {
        for sql in [
            "SELECT t.attr FROM quarry_t.t t",
            "SELECT (t).attr FROM quarry_t.t t",
            "SELECT 1::quarry_t.ty",
            "SELECT CAST(1 AS quarry_t.ty)",
            "SELECT 1::quarry_t.dom",
            "SELECT quarry_t.agg(1)",
            "SELECT quarry_cat()",
            "SELECT 1 BETWEEN 'a'::text AND 'b'::text",
            "SELECT 1 IN (SELECT 'a'::text)",
            "SELECT CASE 1 WHEN 'a'::text THEN 1 END",
        ] {
            assert!(
                matches!(ro.execute(sql).await, Err(AppError::VolatileFunction(_))),
                "{sql}"
            );
        }
    };
    checks.await;
    rw.execute("DROP CAST (int AS quarry_t.ty)").await.unwrap();
    rw.execute("DROP FUNCTION pg_catalog.quarry_cat()")
        .await
        .unwrap();
    rw.execute("DROP SCHEMA quarry_t CASCADE").await.unwrap();
}

#[tokio::test]
async fn schema_tree_lists_user_objects_in_read_only_sessions() {
    let _ddl = SCHEMA_DDL.lock().await;
    let Some(rw) = open(Environment::Dev, false).await else {
        return;
    };
    let Some(ro) = open(Environment::Prod, false).await else {
        return;
    };
    for sql in [
        "DROP SCHEMA IF EXISTS quarry_meta CASCADE",
        "CREATE SCHEMA quarry_meta",
        "CREATE TABLE quarry_meta.orders (id bigserial PRIMARY KEY, total numeric(10,2) NOT NULL DEFAULT 0, note text)",
        "COMMENT ON TABLE quarry_meta.orders IS 'customer orders'",
        "COMMENT ON COLUMN quarry_meta.orders.total IS 'in EUR'",
        "CREATE TABLE quarry_meta.lines (order_id bigint REFERENCES quarry_meta.orders (id), qty int)",
        "CREATE VIEW quarry_meta.big_orders AS SELECT * FROM quarry_meta.orders WHERE total > 100",
        "CREATE MATERIALIZED VIEW quarry_meta.totals AS SELECT sum(total) FROM quarry_meta.orders",
        "CREATE FUNCTION quarry_meta.f(a int, b text) RETURNS int LANGUAGE sql AS 'SELECT a'",
        "CREATE TABLE quarry_meta.events (at date) PARTITION BY RANGE (at)",
        "CREATE TABLE quarry_meta.events_2026 PARTITION OF quarry_meta.events FOR VALUES FROM ('2026-01-01') TO ('2027-01-01')",
    ] {
        rw.execute(sql)
            .await
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
    }
    let checks =
        async {
            let tree = ro.schema_tree().await.unwrap();
            assert!(tree.schemas.contains(&"quarry_meta".to_string()));
            assert!(!tree.schemas.iter().any(|s| s == "pg_catalog"
                || s == "information_schema"
                || s.starts_with("pg_toast")));
            let rel = |name: &str| {
                tree.relations
                    .iter()
                    .find(|r| r.schema == "quarry_meta" && r.name == name)
            };
            assert_eq!(rel("orders").unwrap().kind, metadata::RelationKind::Table);
            assert_eq!(
                rel("orders").unwrap().comment.as_deref(),
                Some("customer orders")
            );
            assert_eq!(
                rel("big_orders").unwrap().kind,
                metadata::RelationKind::View
            );
            assert_eq!(
                rel("totals").unwrap().kind,
                metadata::RelationKind::MaterializedView
            );
            assert_eq!(
                rel("orders_id_seq").unwrap().kind,
                metadata::RelationKind::Sequence
            );
            assert_eq!(
                rel("events").unwrap().kind,
                metadata::RelationKind::PartitionedTable
            );
            assert!(
                rel("events_2026").is_none(),
                "partitions are listed under their parent only"
            );
            // dblink is installed on the test server; extension members are hidden.
            assert!(!tree.functions.iter().any(|f| f.name.starts_with("dblink")));
            let f = tree
                .functions
                .iter()
                .find(|f| f.schema == "quarry_meta" && f.name == "f")
                .unwrap();
            assert_eq!(
                (f.arguments.as_str(), f.kind),
                ("a integer, b text", "function")
            );

            let cols = ro.columns(rel("orders").unwrap().oid).await.unwrap();
            let names: Vec<_> = cols.iter().map(|c| c.name.as_str()).collect();
            assert_eq!(names, ["id", "total", "note"]);
            assert!(
                cols[0].primary_key
                    && cols[0].not_null
                    && cols[0].default.as_deref().unwrap().starts_with("nextval")
            );
            assert_eq!(cols[1].type_name, "numeric(10,2)");
            assert_eq!(cols[1].comment.as_deref(), Some("in EUR"));
            assert!(!cols[2].not_null && !cols[2].primary_key);
            let lines = ro.columns(rel("lines").unwrap().oid).await.unwrap();
            assert!(lines[0].foreign_key);
            // Catalog queries ran inside READ ONLY transactions and left the session clean.
            assert_eq!(scalar(&ro, "SHOW transaction_read_only").await, json!("on"));
        };
    checks.await;
    rw.execute("DROP SCHEMA quarry_meta CASCADE").await.unwrap();
}

/// The generated DDL recreates the same structure: describe, drop, run the script, describe again.
#[tokio::test]
async fn relation_details_and_ddl_round_trip() {
    let _ddl = SCHEMA_DDL.lock().await;
    let Some(rw) = open(Environment::Dev, false).await else {
        return;
    };
    let Some(ro) = open(Environment::Prod, false).await else {
        return;
    };
    let setup = [
        "DROP SCHEMA IF EXISTS quarry_struct CASCADE",
        "CREATE SCHEMA quarry_struct",
        "CREATE TABLE quarry_struct.users (id int GENERATED ALWAYS AS IDENTITY PRIMARY KEY, email text NOT NULL UNIQUE)",
        "CREATE TABLE quarry_struct.\"Orders\" (id bigint GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY, \
           user_id int NOT NULL REFERENCES quarry_struct.users (id) ON DELETE CASCADE, \
           total numeric(10,2) NOT NULL DEFAULT 0 CHECK (total >= 0), \
           double numeric GENERATED ALWAYS AS (total * 2) STORED, \
           note text COLLATE \"C\", created_at timestamptz DEFAULT now())",
        "CREATE INDEX orders_user ON quarry_struct.\"Orders\" (user_id) WHERE total > 0",
        "COMMENT ON TABLE quarry_struct.\"Orders\" IS 'customer''s orders'",
        "COMMENT ON COLUMN quarry_struct.\"Orders\".total IS 'in EUR'",
        "CREATE FUNCTION quarry_struct.touch() RETURNS trigger LANGUAGE plpgsql AS $$BEGIN RETURN NEW; END$$",
        "CREATE TRIGGER touch BEFORE UPDATE ON quarry_struct.\"Orders\" FOR EACH ROW EXECUTE FUNCTION quarry_struct.touch()",
        "CREATE VIEW quarry_struct.big AS SELECT id, total FROM quarry_struct.\"Orders\" WHERE total > 100",
        "ALTER TABLE quarry_struct.\"Orders\" DISABLE TRIGGER touch",
        "ALTER TABLE quarry_struct.users ENABLE ROW LEVEL SECURITY",
        "ALTER TABLE quarry_struct.users FORCE ROW LEVEL SECURITY",
    ];
    for sql in setup {
        rw.execute(sql)
            .await
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
    }
    let oid = |name: &'static str| {
        let ro = &ro;
        async move {
            let tree = ro.schema_tree().await.unwrap();
            tree.relations
                .iter()
                .find(|r| r.schema == "quarry_struct" && r.name == name)
                .unwrap()
                .oid
        }
    };
    let orders = ro.relation_details(oid("Orders").await).await.unwrap();
    let users = ro.relation_details(oid("users").await).await.unwrap();
    let view = ro.relation_details(oid("big").await).await.unwrap();
    assert_eq!(orders.columns[0].identity, Some("by-default"));
    assert_eq!(orders.columns[3].generated, Some("stored"));
    assert!(orders.columns[4].collation.is_some());
    let kinds: Vec<_> = orders.constraints.iter().map(|k| k.kind).collect();
    assert_eq!(kinds, ["primary-key", "foreign-key", "check"]);
    assert!(
        orders
            .indexes
            .iter()
            .any(|i| i.name == "orders_user" && !i.constraint)
    );
    assert!(orders.indexes.iter().any(|i| i.primary && i.constraint));
    assert_eq!(orders.triggers.len(), 1);
    assert!(!orders.triggers[0].enabled);
    assert!(
        orders.ddl.contains("DISABLE TRIGGER touch;"),
        "{}",
        orders.ddl
    );
    assert!(
        users.ddl.contains("FORCE ROW LEVEL SECURITY;"),
        "{}",
        users.ddl
    );
    assert_eq!(users.referenced_by.len(), 1);
    assert!(users.referenced_by[0].from.ends_with("\"Orders\""));
    assert!(
        orders
            .ddl
            .contains("COMMENT ON TABLE quarry_struct.\"Orders\" IS 'customer''s orders';"),
        "{}",
        orders.ddl
    );
    assert!(
        view.ddl.starts_with("CREATE VIEW quarry_struct.big AS"),
        "{}",
        view.ddl
    );
    assert!(ro.relation_details(0).await.is_err());

    // Recreate from the generated scripts (the function is not part of any table's DDL).
    let (users_ddl, orders_ddl, view_ddl) =
        (users.ddl.clone(), orders.ddl.clone(), view.ddl.clone());
    for sql in [
        "DROP SCHEMA quarry_struct CASCADE",
        "CREATE SCHEMA quarry_struct",
        "CREATE FUNCTION quarry_struct.touch() RETURNS trigger LANGUAGE plpgsql AS $$BEGIN RETURN NEW; END$$",
    ] {
        rw.execute(sql).await.unwrap();
    }
    for script in [&users_ddl, &orders_ddl, &view_ddl] {
        for stmt in pg_query::split_with_parser(script).unwrap() {
            rw.execute(stmt)
                .await
                .unwrap_or_else(|e| panic!("{stmt}: {e}"));
        }
    }
    assert_eq!(
        ro.relation_details(oid("users").await).await.unwrap().ddl,
        users_ddl
    );
    assert_eq!(
        ro.relation_details(oid("Orders").await).await.unwrap().ddl,
        orders_ddl
    );
    assert_eq!(
        ro.relation_details(oid("big").await).await.unwrap().ddl,
        view_ddl
    );
    rw.execute("DROP SCHEMA quarry_struct CASCADE")
        .await
        .unwrap();
}

#[tokio::test]
async fn schema_graph_has_tables_columns_and_foreign_keys() {
    let _ddl = SCHEMA_DDL.lock().await;
    let Some(rw) = open(Environment::Dev, false).await else {
        return;
    };
    let Some(ro) = open(Environment::Prod, false).await else {
        return;
    };
    for sql in [
        "DROP SCHEMA IF EXISTS quarry_graph CASCADE",
        "DROP SCHEMA IF EXISTS quarry_graph_ext CASCADE",
        "CREATE SCHEMA quarry_graph",
        "CREATE SCHEMA quarry_graph_ext",
        "CREATE TABLE quarry_graph_ext.tenants (id int PRIMARY KEY)",
        "CREATE TABLE quarry_graph.users (id int PRIMARY KEY, tenant int REFERENCES quarry_graph_ext.tenants)",
        "CREATE TABLE quarry_graph.memberships (a int, b int, user_id int REFERENCES quarry_graph.users, \
           PRIMARY KEY (a, b))",
        "CREATE TABLE quarry_graph.notes (a int, b int, FOREIGN KEY (b, a) REFERENCES quarry_graph.memberships (b, a))",
        "CREATE TABLE quarry_graph.events (at date, user_id int REFERENCES quarry_graph.users) PARTITION BY RANGE (at)",
        "CREATE TABLE quarry_graph.events_1 PARTITION OF quarry_graph.events FOR VALUES FROM ('2026-01-01') TO ('2027-01-01')",
    ] {
        rw.execute(sql)
            .await
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
    }
    let g = ro.schema_graph("quarry_graph").await.unwrap();
    let names: Vec<_> = g.tables.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(
        names,
        ["events", "memberships", "notes", "users"],
        "partitions left out"
    );
    let users = g.tables.iter().find(|t| t.name == "users").unwrap();
    assert!(users.columns[0].primary_key && users.columns[1].foreign_key);
    let fk = |table: &str| {
        g.foreign_keys
            .iter()
            .filter(|k| k.from.table == table)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        fk("users")[0].to.schema,
        "quarry_graph_ext",
        "cross-schema targets are kept"
    );
    assert_eq!(fk("notes")[0].from.columns, ["b", "a"]);
    assert_eq!(
        fk("notes")[0].to.columns,
        ["b", "a"],
        "column order follows the key"
    );
    assert_eq!(
        fk("events").len(),
        1,
        "partition copies of a foreign key are left out"
    );
    // The other schema sees the incoming key too.
    let ext = ro.schema_graph("quarry_graph_ext").await.unwrap();
    assert_eq!(ext.foreign_keys.len(), 1);
    assert!(
        ro.schema_graph("no_such_schema")
            .await
            .unwrap()
            .tables
            .is_empty()
    );
    for sql in [
        "DROP SCHEMA quarry_graph CASCADE",
        "DROP SCHEMA quarry_graph_ext CASCADE",
    ] {
        rw.execute(sql).await.unwrap();
    }
}

#[tokio::test]
async fn health_reports_maintenance_wraparound_and_xmin_holders() {
    let _ddl = SCHEMA_DDL.lock().await;
    let Some(rw) = open(Environment::Dev, false).await else {
        return;
    };
    let Some(ro) = open(Environment::Prod, false).await else {
        return;
    };
    for sql in [
        "DROP SCHEMA IF EXISTS quarry_health CASCADE",
        "CREATE SCHEMA quarry_health",
        "CREATE TABLE quarry_health.busy (id int) WITH (autovacuum_enabled = false, autovacuum_vacuum_scale_factor = 0.5)",
        "INSERT INTO quarry_health.busy SELECT generate_series(1, 1000)",
        "ANALYZE quarry_health.busy",
        "DELETE FROM quarry_health.busy WHERE id <= 400",
        // An open session reports its statistics only every ~10 s when idle; this makes it immediate.
        "SELECT pg_stat_force_next_flush()",
    ] {
        rw.execute(sql)
            .await
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
    }
    // Statistics reach the views when the writing session goes idle; give them a moment.
    let mut health = ro.health().await.unwrap();
    for _ in 0..20 {
        if health
            .tables
            .iter()
            .any(|t| t.name == "busy" && t.dead_rows >= 400)
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        health = ro.health().await.unwrap();
    }
    let db = &health.database;
    assert!(db.xid_age > 0 && db.freeze_max_age > 0 && db.autovacuum);
    assert!(db.full_visibility, "the test role is a superuser");
    let busy = health
        .tables
        .iter()
        .find(|t| t.schema == "quarry_health" && t.name == "busy")
        .unwrap();
    assert_eq!(busy.dead_rows, 400);
    assert!(!busy.autovacuum_enabled);
    assert!(busy.last_analyze.is_some() && busy.last_vacuum.is_none());
    // threshold 50 (default) + 0.5 (override) * 1000 rows
    assert!(
        (busy.vacuum_threshold - 550.0).abs() < 1.0,
        "{}",
        busy.vacuum_threshold
    );
    assert!(busy.xid_age > 0);
    // Sessions that hold back the xmin horizon. Other tests run in parallel and the list keeps only
    // the oldest few, so another session uses up transaction IDs to make ours the oldest.
    let Some(other) = open(Environment::Dev, false).await else {
        return;
    };
    let pid = scalar(&rw, "SELECT pg_backend_pid()::text").await;
    let holds = |holders: &[crate::db::health::XminHolder]| {
        holders.iter().any(|h| {
            json!(h.id) == pid && h.age >= 300 && h.state.as_deref() == Some("idle in transaction")
        })
    };
    // A reader in a REPEATABLE READ snapshot: backend_xmin.
    rw.execute("BEGIN ISOLATION LEVEL REPEATABLE READ")
        .await
        .unwrap();
    rw.execute("SELECT count(*) FROM quarry_health.busy")
        .await
        .unwrap();
    for _ in 0..300 {
        other.execute("SELECT pg_current_xact_id()").await.unwrap();
    }
    let holders = ro.health().await.unwrap().xmin_holders;
    assert!(holds(&holders), "{holders:?}");
    rw.execute("ROLLBACK").await.unwrap();
    // A writer idle in a READ COMMITTED transaction: no backend_xmin, only a backend_xid.
    rw.execute("BEGIN").await.unwrap();
    rw.execute("INSERT INTO quarry_health.busy VALUES (1)")
        .await
        .unwrap();
    for _ in 0..300 {
        other.execute("SELECT pg_current_xact_id()").await.unwrap();
    }
    let holders = ro.health().await.unwrap().xmin_holders;
    assert!(holds(&holders), "{holders:?}");
    rw.execute("ROLLBACK").await.unwrap();
    rw.execute("DROP SCHEMA quarry_health CASCADE")
        .await
        .unwrap();
}

#[tokio::test]
async fn estimates_plan_writes_without_running_them() {
    let _ddl = SCHEMA_DDL.lock().await;
    let Some(rw) = open(Environment::Dev, false).await else {
        return;
    };
    let Some(ro) = open(Environment::Prod, false).await else {
        return;
    };
    for sql in [
        "DROP SCHEMA IF EXISTS quarry_est CASCADE",
        "CREATE SCHEMA quarry_est",
        "CREATE TABLE quarry_est.t (id int PRIMARY KEY, a int)",
        "CREATE SEQUENCE quarry_est.s",
        "INSERT INTO quarry_est.t SELECT g, 0 FROM generate_series(1, 5000) g",
        "ANALYZE quarry_est.t",
    ] {
        rw.execute(sql)
            .await
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
    }
    let rows = |e: estimate::Estimate| {
        e.rows
            .unwrap_or_else(|| panic!("{:?} {:?}", e.reason, e.detail))
    };
    // Both session kinds; the read-only (production) one too, where the write itself would be blocked.
    for s in [&rw, &ro] {
        let all = rows(s.estimate_rows("DELETE FROM quarry_est.t").await.unwrap());
        assert!((4000.0..=6000.0).contains(&all), "{all}");
        let few = rows(
            s.estimate_rows("UPDATE quarry_est.t SET a = 1 WHERE id < 10")
                .await
                .unwrap(),
        );
        assert!(few < 100.0, "{few}");
    }
    // A subquery's InitPlan is not the rows being deleted.
    let most = rows(
        ro.estimate_rows("DELETE FROM quarry_est.t WHERE id > (SELECT min(id) FROM quarry_est.t)")
            .await
            .unwrap(),
    );
    assert!(most > 100.0, "{most}");
    // Planned, never executed: the volatile nextval() did not run and nothing changed.
    ro.estimate_rows("UPDATE quarry_est.t SET a = nextval('quarry_est.s')")
        .await
        .unwrap();
    assert_eq!(
        scalar(&rw, "SELECT count(*) FROM quarry_est.t WHERE a <> 0").await,
        json!("0")
    );
    assert_eq!(
        scalar(&rw, "SELECT last_value FROM quarry_est.s").await,
        json!("1")
    );
    assert_eq!(
        scalar(&rw, "SELECT is_called FROM quarry_est.s").await,
        json!(false)
    );
    // Mislabelled STABLE user code runs while planning; a lock it takes is released and reported.
    rw.execute(
        "CREATE FUNCTION quarry_est.stab() RETURNS int STABLE LANGUAGE plpgsql \
         AS $$ BEGIN PERFORM pg_advisory_lock(4545); RETURN 10; END $$",
    )
    .await
    .unwrap();
    let locked = ro
        .estimate_rows("DELETE FROM quarry_est.t WHERE id < quarry_est.stab()")
        .await;
    assert!(
        matches!(locked, Err(AppError::UnsafeSession(_))),
        "{locked:?}"
    );
    let held = "SELECT count(*) FROM pg_locks WHERE locktype = 'advisory' AND objid = 4545";
    assert_eq!(scalar(&rw, held).await, json!("0"));
    // Nothing to estimate for other statements.
    for sql in [
        "SELECT 1",
        "TRUNCATE quarry_est.t",
        "CREATE TABLE x (a int)",
    ] {
        assert_eq!(
            rw.estimate_rows(sql).await.unwrap().reason,
            Some("not-a-dml"),
            "{sql}"
        );
    }
    // Inside the user's own transaction: no estimate, and their transaction stays open.
    rw.execute("BEGIN").await.unwrap();
    rw.execute("INSERT INTO quarry_est.t VALUES (-1, 0)")
        .await
        .unwrap();
    assert_eq!(
        rw.estimate_rows("DELETE FROM quarry_est.t")
            .await
            .unwrap()
            .reason,
        Some("open-transaction")
    );
    assert_eq!(
        scalar(&rw, "SELECT count(*) FROM quarry_est.t WHERE id = -1").await,
        json!("1")
    );
    rw.execute("ROLLBACK").await.unwrap();
    // A lock held elsewhere: the estimate gives up quickly instead of waiting.
    let Some(locker) = open(Environment::Dev, false).await else {
        return;
    };
    locker.execute("BEGIN").await.unwrap();
    locker
        .execute("LOCK TABLE quarry_est.t IN ACCESS EXCLUSIVE MODE")
        .await
        .unwrap();
    let blocked = ro.estimate_rows("DELETE FROM quarry_est.t").await.unwrap();
    assert_eq!(blocked.reason, Some("unavailable"), "{:?}", blocked.detail);
    locker.execute("ROLLBACK").await.unwrap();
    // The session is still usable afterwards.
    assert_eq!(scalar(&ro, "SELECT 1").await, json!(1));
    rw.execute("DROP SCHEMA quarry_est CASCADE").await.unwrap();
}

mod grid_edit {
    use super::*;
    use crate::audit::AuditEvent;
    use crate::db::edit::{Edit, EditBatch, Field};

    fn f(column: i16, value: Option<&str>) -> Field {
        Field {
            column,
            value: value.map(str::to_string),
        }
    }

    async fn setup(rw: &Session) -> u32 {
        for sql in [
            "DROP SCHEMA IF EXISTS quarry_edit CASCADE",
            "CREATE SCHEMA quarry_edit",
            "CREATE TABLE quarry_edit.t (id int PRIMARY KEY, note text, n int NOT NULL DEFAULT 5, \
               made timestamptz DEFAULT now())",
            "INSERT INTO quarry_edit.t (id, note) VALUES (1, 'one'), (2, 'two'), (3, 'three')",
            "CREATE VIEW quarry_edit.v AS SELECT * FROM quarry_edit.t",
            "CREATE TABLE quarry_edit.nokey (a int)",
        ] {
            rw.execute(sql)
                .await
                .unwrap_or_else(|e| panic!("{sql}: {e}"));
        }
        match scalar(rw, "SELECT 'quarry_edit.t'::regclass::oid").await {
            Value::String(s) => s.parse().unwrap(),
            Value::Number(n) => n.as_u64().unwrap() as u32,
            other => panic!("{other:?}"),
        }
    }

    fn no_audit() -> impl Fn(AuditEvent) -> AppResult<()> + Sync {
        |_| panic!("only production edits are audited")
    }

    #[tokio::test]
    async fn applies_a_batch_atomically_with_conflict_checks() {
        let _ddl = SCHEMA_DDL.lock().await;
        let Some(rw) = open(Environment::Dev, false).await else {
            return;
        };
        let table = setup(&rw).await;
        // The result columns know where they came from.
        let r = rw
            .execute("SELECT id, note, n + 1 AS calc FROM quarry_edit.t ORDER BY id")
            .await
            .unwrap();
        assert_eq!(
            (r.columns[0].table_oid, r.columns[0].column_id),
            (Some(table), Some(1))
        );
        assert_eq!(r.columns[2].table_oid, None);
        let target = rw.edit_target(table).await.unwrap();
        assert_eq!(
            (target.primary_key.clone(), target.problem),
            (vec![1], None)
        );

        let batch = EditBatch {
            table,
            expected: None,
            returning: vec![1, 2, 3],
            edits: vec![
                Edit::Update {
                    key: vec![f(1, Some("1"))],
                    set: vec![f(2, Some("it's"))],
                    original: vec![f(2, Some("one"))],
                },
                Edit::Delete {
                    key: vec![f(1, Some("2"))],
                },
                Edit::Insert {
                    values: vec![f(1, Some("4")), f(2, None)],
                },
            ],
        };
        let preview = rw.preview_edits(&batch).await.unwrap();
        assert!(
            preview[0].contains("'it''s'::pg_catalog.text"),
            "{preview:?}"
        );
        let applied = rw.apply_edits(&batch, None, &no_audit()).await.unwrap();
        assert_eq!(
            applied.rows[0],
            Some(vec![json!(1), json!("it's"), json!(5)])
        );
        assert_eq!(applied.rows[1], None);
        assert_eq!(
            applied.rows[2],
            Some(vec![json!(4), Value::Null, json!(5)]),
            "defaults come back"
        );
        assert_eq!(
            scalar(
                &rw,
                "SELECT string_agg(id::text, ',' ORDER BY id) FROM quarry_edit.t"
            )
            .await,
            json!("1,3,4")
        );

        // A stale original value (someone changed the row since) rolls back the whole batch.
        let stale = EditBatch {
            table,
            expected: None,
            returning: vec![],
            edits: vec![
                Edit::Delete {
                    key: vec![f(1, Some("3"))],
                },
                Edit::Update {
                    key: vec![f(1, Some("1"))],
                    set: vec![f(2, Some("x"))],
                    original: vec![f(2, Some("one"))],
                },
            ],
        };
        let err = rw.apply_edits(&stale, None, &no_audit()).await.unwrap_err();
        assert!(err.to_string().contains("nothing was applied"), "{err}");
        assert_eq!(
            scalar(&rw, "SELECT count(*) FROM quarry_edit.t").await,
            json!("3"),
            "the delete was rolled back"
        );
        // A value that is not valid for the column is a database error; nothing changes.
        let bad = EditBatch {
            table,
            expected: None,
            returning: vec![],
            edits: vec![Edit::Update {
                key: vec![f(1, Some("1"))],
                set: vec![f(3, Some("abc"))],
                original: vec![],
            }],
        };
        assert!(rw.apply_edits(&bad, None, &no_audit()).await.is_err());
        // Not inside a transaction the user opened.
        rw.execute("BEGIN").await.unwrap();
        assert!(rw.apply_edits(&batch, None, &no_audit()).await.is_err());
        assert_eq!(
            scalar(&rw, "SELECT 1").await,
            json!(1),
            "the user's transaction is still open and usable"
        );
        rw.execute("ROLLBACK").await.unwrap();
        // Views and tables without a primary key are not editable.
        for name in ["v", "nokey"] {
            let oid =
                match scalar(&rw, &format!("SELECT 'quarry_edit.{name}'::regclass::oid")).await {
                    Value::String(s) => s.parse::<u32>().unwrap(),
                    Value::Number(n) => n.as_u64().unwrap() as u32,
                    other => panic!("{other:?}"),
                };
            assert!(
                rw.edit_target(oid).await.unwrap().problem.is_some(),
                "{name}"
            );
        }
        rw.execute("DROP SCHEMA quarry_edit CASCADE").await.unwrap();
    }

    #[tokio::test]
    async fn review_findings_hold() {
        let _ddl = SCHEMA_DDL.lock().await;
        let Some(rw) = open(Environment::Dev, false).await else {
            return;
        };
        let table = setup(&rw).await;
        for sql in [
            "CREATE TABLE quarry_edit.k (code varchar(3) PRIMARY KEY, doc jsonb, flags bit(3))",
            "INSERT INTO quarry_edit.k VALUES ('abc', '{\"a\": 1}', B'101')",
            "CREATE TABLE quarry_edit.kid () INHERITS (quarry_edit.t)",
            "INSERT INTO quarry_edit.kid (id, note) VALUES (77, 'child')",
        ] {
            rw.execute(sql)
                .await
                .unwrap_or_else(|e| panic!("{sql}: {e}"));
        }
        let k = match scalar(&rw, "SELECT 'quarry_edit.k'::regclass::oid").await {
            Value::String(s) => s.parse::<u32>().unwrap(),
            Value::Number(n) => n.as_u64().unwrap() as u32,
            other => panic!("{other:?}"),
        };
        let one = |edit: Edit| EditBatch {
            table: k,
            expected: None,
            returning: vec![],
            edits: vec![edit],
        };
        // Too long for varchar(3): an error, not a silent truncation.
        let long = one(Edit::Update {
            key: vec![f(1, Some("abc"))],
            set: vec![f(1, Some("abcdef"))],
            original: vec![f(1, Some("abc"))],
        });
        let err = rw.apply_edits(&long, None, &no_audit()).await.unwrap_err();
        assert!(err.to_string().contains("too long"), "{err}");
        // A key longer than the column no longer matches the stored key by truncation.
        let loose = one(Edit::Delete {
            key: vec![f(1, Some("abcZZZ"))],
        });
        assert!(rw.apply_edits(&loose, None, &no_audit()).await.is_err());
        // bit(3) is written whole, not cut to one bit.
        let bits = one(Edit::Update {
            key: vec![f(1, Some("abc"))],
            set: vec![f(3, Some("011"))],
            original: vec![],
        });
        rw.apply_edits(&bits, None, &no_audit()).await.unwrap();
        assert_eq!(
            scalar(&rw, "SELECT flags::text FROM quarry_edit.k").await,
            json!("011")
        );
        // jsonb is compared as text: a concurrent change is caught.
        rw.execute("UPDATE quarry_edit.k SET doc = '{\"a\": 2}'")
            .await
            .unwrap();
        let stale = one(Edit::Update {
            key: vec![f(1, Some("abc"))],
            set: vec![f(2, Some("{}"))],
            original: vec![f(2, Some("{\"a\": 1}"))],
        });
        assert!(rw.apply_edits(&stale, None, &no_audit()).await.is_err());
        let fresh = one(Edit::Update {
            key: vec![f(1, Some("abc"))],
            set: vec![f(2, Some("{}"))],
            original: vec![f(2, Some("{\"a\": 2}"))],
        });
        rw.apply_edits(&fresh, None, &no_audit()).await.unwrap();
        // ONLY: a child row with a key the parent does not have is never touched through the parent.
        let child = EditBatch {
            table,
            expected: None,
            returning: vec![],
            edits: vec![Edit::Delete {
                key: vec![f(1, Some("77"))],
            }],
        };
        assert!(rw.apply_edits(&child, None, &no_audit()).await.is_err());
        assert_eq!(
            scalar(&rw, "SELECT count(*) FROM quarry_edit.kid").await,
            json!("1")
        );
        // What runs must be what was reviewed.
        let mut reviewed = one(Edit::Delete {
            key: vec![f(1, Some("abc"))],
        });
        reviewed.expected = Some(vec!["DELETE FROM somewhere_else".into()]);
        let err = rw
            .apply_edits(&reviewed, None, &no_audit())
            .await
            .unwrap_err();
        assert!(err.to_string().contains("review them again"), "{err}");
        assert_eq!(
            scalar(&rw, "SELECT count(*) FROM quarry_edit.k").await,
            json!("1")
        );
        rw.execute("DROP SCHEMA quarry_edit CASCADE").await.unwrap();
    }

    #[tokio::test]
    async fn production_needs_an_unlock_the_name_and_an_audit() {
        let _ddl = SCHEMA_DDL.lock().await;
        let Some(rw) = open(Environment::Dev, false).await else {
            return;
        };
        let Some(prod) = open(Environment::Prod, false).await else {
            return;
        };
        let table = setup(&rw).await;
        let db = target().unwrap().0.database;
        let batch = EditBatch {
            table,
            expected: None,
            returning: vec![],
            edits: vec![Edit::Update {
                key: vec![f(1, Some("1"))],
                set: vec![f(2, Some("prod"))],
                original: vec![f(2, Some("one"))],
            }],
        };
        let events = std::sync::Mutex::new(Vec::new());
        let audit = |e: AuditEvent| {
            events.lock().unwrap().push(e);
            Ok(())
        };
        // Locked: refused, even with the name.
        assert!(matches!(
            prod.apply_edits(&batch, Some(&db), &audit).await,
            Err(AppError::ReadOnly(_))
        ));
        prod.start_unlock(Duration::from_secs(60));
        assert!(matches!(
            prod.apply_edits(&batch, Some("wrong"), &audit).await,
            Err(AppError::ConfirmationRequired(_))
        ));
        // The audit log is written first: if it fails, nothing runs.
        let failing = |_: AuditEvent| Err(AppError::Audit("disk full".into()));
        assert!(prod.apply_edits(&batch, Some(&db), &failing).await.is_err());
        assert_eq!(
            scalar(&rw, "SELECT note FROM quarry_edit.t WHERE id = 1").await,
            json!("one")
        );
        prod.apply_edits(&batch, Some(&db), &audit).await.unwrap();
        assert_eq!(
            scalar(&rw, "SELECT note FROM quarry_edit.t WHERE id = 1").await,
            json!("prod")
        );
        let kinds: Vec<_> = events
            .lock()
            .unwrap()
            .iter()
            .map(|e| match e {
                AuditEvent::Write { .. } => "write",
                AuditEvent::WriteResult { .. } => "result",
                _ => "other",
            })
            .collect();
        // Refused attempts never reach this log; the applied one is a write followed by its result.
        assert_eq!(kinds, ["write", "result"]);
        // The session is read-only again for ordinary statements.
        assert!(prod.execute("SELECT 1").await.is_ok());
        assert_eq!(
            scalar(&prod, "SHOW transaction_read_only").await,
            json!("on")
        );
        rw.execute("DROP SCHEMA quarry_edit CASCADE").await.unwrap();
    }
}

#[tokio::test]
async fn pages_and_full_exports_re_run_reads_safely() {
    use crate::db::reread::ExportFormat;
    let _ddl = SCHEMA_DDL.lock().await;
    let Some(rw) = open(Environment::Dev, false).await else {
        return;
    };
    let Some(ro) = open(Environment::Prod, false).await else {
        return;
    };
    for sql in [
        "DROP SCHEMA IF EXISTS quarry_page CASCADE",
        "CREATE SCHEMA quarry_page",
        "CREATE TABLE quarry_page.t AS SELECT g AS id, 'row ' || g AS note FROM generate_series(1, 5000) g",
        "CREATE SEQUENCE quarry_page.s",
        "CREATE FUNCTION quarry_page.bump() RETURNS bigint LANGUAGE sql VOLATILE AS 'SELECT nextval(''quarry_page.s'')'",
    ] {
        rw.execute(sql)
            .await
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
    }
    let q = "SELECT id, note FROM quarry_page.t ORDER BY id -- trailing comment";
    for s in [&rw, &ro] {
        let page = s.fetch_page(q, 1000, 1000).await.unwrap();
        assert_eq!(page.rows.len(), 1000);
        assert_eq!(page.rows[0][0], json!(1001));
        assert!(page.truncated, "more rows follow");
        let last = s.fetch_page(q, 4500, 1000).await.unwrap();
        assert_eq!((last.rows.len(), last.truncated), (500, false));
        assert_eq!(last.columns[0].table_oid, page.columns[0].table_oid);
    }
    // Re-running cannot repeat a side effect, even on a read-write session.
    assert!(
        rw.fetch_page("SELECT quarry_page.bump()", 0, 10)
            .await
            .is_err()
    );
    assert!(
        rw.fetch_page("SELECT nextval('quarry_page.s')", 0, 10)
            .await
            .is_err()
    );
    assert_eq!(
        scalar(&rw, "SELECT is_called FROM quarry_page.s").await,
        json!(false)
    );
    for sql in [
        "DELETE FROM quarry_page.t RETURNING *",
        "SELECT 1; SELECT 2",
        "SHOW search_path",
    ] {
        assert!(rw.fetch_page(sql, 0, 10).await.is_err(), "{sql}");
    }
    // Not inside the user's own transaction.
    rw.execute("BEGIN").await.unwrap();
    assert!(rw.fetch_page(q, 0, 10).await.is_err());
    rw.execute("ROLLBACK").await.unwrap();

    // Full export: every row, past the grid's limits, straight to a file.
    let dir = std::env::temp_dir().join(format!("quarry-export-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let csv = dir.join("t.csv");
    let summary = ro
        .export_all(q, ExportFormat::Csv, true, &csv)
        .await
        .unwrap();
    let text = std::fs::read_to_string(&csv).unwrap();
    assert_eq!(text.lines().count(), 5001, "header + every row");
    assert!(text.starts_with("id,note\n1,row 1\n"), "{}", &text[..40]);
    assert_eq!(summary.bytes as usize, text.len());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&csv).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    let tsv = dir.join("t.tsv");
    rw.export_all(q, ExportFormat::Tsv, false, &tsv)
        .await
        .unwrap();
    assert!(
        std::fs::read_to_string(&tsv)
            .unwrap()
            .starts_with("1\trow 1\n")
    );
    let js = dir.join("t.json");
    let summary = rw
        .export_all(q, ExportFormat::Json, true, &js)
        .await
        .unwrap();
    let parsed: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(&js).unwrap()).unwrap();
    assert_eq!((parsed.len(), summary.rows), (5000, Some(5000)));
    assert_eq!(parsed[0], json!({"id": 1, "note": "row 1"}));
    // XLSX: typed cells, bytea in full, every row; a re-run cannot repeat a side effect.
    let xlsx = dir.join("t.xlsx");
    let summary = ro
        .export_all(
            "SELECT id, note, id::int8 * 1000 AS big, decode(repeat('ab', 300), 'hex') AS raw \
             FROM quarry_page.t ORDER BY id",
            ExportFormat::Xlsx,
            true,
            &xlsx,
        )
        .await
        .unwrap();
    assert_eq!(summary.rows, Some(5000));
    assert_eq!(summary.bytes, std::fs::metadata(&xlsx).unwrap().len());
    let sheet = std::process::Command::new("unzip")
        .args(["-p", xlsx.to_str().unwrap(), "xl/worksheets/sheet1.xml"])
        .output()
        .unwrap()
        .stdout;
    let sheet = String::from_utf8(sheet).unwrap();
    assert!(
        sheet.contains("<c r=\"C5001\"><v>5000000</v>"),
        "int8 as a number"
    );
    assert!(sheet.contains("<c r=\"D5001\""));
    assert!(
        sheet.contains(&format!("\\x{}", "ab".repeat(300))),
        "bytea in full, not the grid's preview"
    );
    // Types without an exact decoder come as the server's text, never as `<type>` or a preview.
    let odd = dir.join("odd.xlsx");
    let summary = ro
        .export_all(
            "SELECT point(1,2) AS p, ARRAY[decode(repeat('ab',300),'hex')] AS raws, \
             int4range(1,5) AS r, '12:00+03'::timetz AS tz, B'101' AS b, ROW(1,'x') AS rec, \
             '24:00'::time AS t, 1 AS p, '' AS empty",
            ExportFormat::Xlsx,
            true,
            &odd,
        )
        .await
        .unwrap();
    assert_eq!(summary.rows, Some(1));
    let sheet = String::from_utf8(
        std::process::Command::new("unzip")
            .args(["-p", odd.to_str().unwrap(), "xl/worksheets/sheet1.xml"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    for expected in [
        "(1,2)",
        &format!("{{\"\\\\x{}\"}}", "ab".repeat(300)),
        "[1,5)",
        "12:00:00+03",
        "101",
        "(1,x)",
        "24:00:00",
    ] {
        assert!(sheet.contains(expected), "{expected} in {sheet}");
    }
    assert!(!sheet.contains("&lt;"), "no <type> placeholder: {sheet}");
    assert!(
        sheet.contains("<c r=\"H2\"><v>1</v>"),
        "duplicate column name by position"
    );
    let none = dir.join("none.xlsx");
    ro.export_all(
        "SELECT FROM generate_series(1, 3)",
        ExportFormat::Xlsx,
        true,
        &none,
    )
    .await
    .unwrap();
    let broken_xlsx = dir.join("broken.xlsx");
    assert!(
        rw.export_all(
            "SELECT quarry_page.bump()",
            ExportFormat::Xlsx,
            true,
            &broken_xlsx
        )
        .await
        .is_err()
    );
    assert!(!broken_xlsx.exists());
    // A failure half-way leaves no partial file behind.
    let broken = dir.join("broken.csv");
    let failing = "SELECT 1 / (g - 4000) FROM generate_series(1, 5000) g";
    assert!(
        ro.export_all(failing, ExportFormat::Csv, true, &broken)
            .await
            .is_err()
    );
    assert!(!broken.exists());
    assert!(
        rw.export_all(
            "SELECT quarry_page.bump()",
            ExportFormat::Csv,
            true,
            &broken
        )
        .await
        .is_err()
    );
    assert_eq!(
        scalar(&rw, "SELECT is_called FROM quarry_page.s").await,
        json!(false)
    );
    // The sessions are fine afterwards.
    assert_eq!(scalar(&ro, "SELECT 1").await, json!(1));
    assert_eq!(
        scalar(&rw, "SHOW transaction_read_only").await,
        json!("off")
    );
    std::fs::remove_dir_all(dir).ok();
    rw.execute("DROP SCHEMA quarry_page CASCADE").await.unwrap();
}

/// The tunnel end to end, with a stand-in for `ssh` that forwards `-L` locally (no sshd here).
#[tokio::test]
async fn connects_through_an_ssh_tunnel_and_reports_its_failures() {
    let Some((conn, password)) = target() else {
        return;
    };
    let dir = std::env::temp_dir().join(format!("quarry-ssh-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let fake = dir.join("ssh");
    std::fs::write(
        &fake,
        r#"#!/usr/bin/env python3
import asyncio, sys
args = sys.argv[1:]
if "StrictHostKeyChecking=yes" not in args or "BatchMode=yes" not in args:
    print("missing safety options", file=sys.stderr); sys.exit(2)
dest = args[-1]
if dest == "badkey":
    print("Host key verification failed.", file=sys.stderr); sys.exit(255)
host, port = args[args.index("-W") + 1].rsplit(":", 1)
if "-L" in args:
    print("no local port may be opened", file=sys.stderr); sys.exit(2)
async def main():
    loop = asyncio.get_running_loop()
    await asyncio.sleep(0.3)  # "authenticating"
    reader, writer = await asyncio.open_connection(host.strip("[]"), int(port))
    stdin = asyncio.StreamReader()
    await loop.connect_read_pipe(lambda: asyncio.StreamReaderProtocol(stdin), sys.stdin.buffer)
    out_t, out_p = await loop.connect_write_pipe(asyncio.streams.FlowControlMixin, sys.stdout.buffer)
    stdout = asyncio.StreamWriter(out_t, out_p, None, loop)
    async def pipe(r, w):
        while data := await r.read(65536):
            w.write(data); await w.drain()
        w.close()
    await asyncio.gather(pipe(stdin, writer), pipe(reader, stdout), return_exceptions=True)
asyncio.run(main())
"#,
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    *crate::tunnel::SSH_PROGRAM.lock().unwrap() = Some(fake);

    let s = Session::connect_via(&conn, Some(&password), Some("kamil@bastion"))
        .await
        .unwrap();
    let info = s.info("c");
    assert_eq!(info.tunnel.as_deref(), Some("kamil@bastion"));
    assert_eq!(scalar(&s, "SELECT 1").await, json!(1));
    // The metadata connection and a cancel request each take their own ssh stream.
    assert!(!s.schema_tree().await.unwrap().schemas.is_empty());
    let sleeping = {
        let s = &s;
        async move { s.execute("SELECT pg_sleep(30)").await }
    };
    let cancelling = async {
        tokio::time::sleep(std::time::Duration::from_millis(800)).await;
        s.cancel().await
    };
    let (slept, cancelled) = tokio::join!(sleeping, cancelling);
    cancelled.unwrap();
    assert_eq!(
        sqlstate(slept.unwrap_err()),
        "57014",
        "cancelled through the tunnel"
    );

    // An unknown host key is never accepted, and the message says what to do.
    let err = Session::connect_via(&conn, Some(&password), Some("badkey"))
        .await
        .err()
        .unwrap();
    assert!(
        matches!(err, AppError::Tunnel(ref m) if m.contains("host key")),
        "{err}"
    );
    // Option-like bastion names never reach the command line.
    assert!(
        Session::connect_via(&conn, Some(&password), Some("-oProxyCommand=x"))
            .await
            .is_err()
    );

    *crate::tunnel::SSH_PROGRAM.lock().unwrap() = None;
    // Closing the session ends every ssh it started (no process left with an open route to prod).
    let running = |dir: &std::path::Path| {
        std::process::Command::new("pgrep")
            .args(["-f", &dir.join("ssh").display().to_string()])
            .output()
            .map(|o| !o.stdout.is_empty())
            .unwrap_or(false)
    };
    assert!(running(&dir), "the session's ssh processes are up");
    drop(s);
    let mut gone = false;
    for _ in 0..40 {
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        if !running(&dir) {
            gone = true;
            break;
        }
    }
    assert!(gone, "ssh processes outlived the session");
    std::fs::remove_dir_all(dir).ok();
}

#[tokio::test]
async fn catalog_queries_need_an_open_session() {
    let Some(s) = open(Environment::Prod, false).await else {
        return;
    };
    let sessions = Sessions::default();
    let s = sessions.insert("c".into(), 0, s).await.unwrap().0;
    sessions.close("c").await;
    assert!(matches!(s.schema_tree().await, Err(AppError::NotConnected)));
}

#[tokio::test]
async fn stop_cancels_a_statement_waiting_for_the_session() {
    let Some(s) = open(Environment::Dev, false).await else {
        return;
    };
    let s = Arc::new(s);
    let first = {
        let s = s.clone();
        tokio::spawn(async move { s.execute("SELECT pg_sleep(1)").await })
    };
    tokio::time::sleep(Duration::from_millis(200)).await;
    let queued = {
        let s = s.clone();
        tokio::spawn(async move {
            s.execute("CREATE TEMP TABLE quarry_should_not_exist (a int)")
                .await
        })
    };
    tokio::time::sleep(Duration::from_millis(100)).await;
    s.cancel().await.unwrap();
    assert_eq!(sqlstate(first.await.unwrap().unwrap_err()), "57014");
    assert!(matches!(queued.await.unwrap(), Err(AppError::Cancelled)));
    // The queued DDL never ran, and the session still works.
    let exists = "SELECT to_regclass('pg_temp.quarry_should_not_exist') IS NOT NULL";
    assert_eq!(scalar(&s, exists).await, json!(false));
}

#[tokio::test]
async fn schema_loads_while_the_user_transaction_is_aborted() {
    let _ddl = SCHEMA_DDL.lock().await;
    let Some(rw) = open(Environment::Dev, false).await else {
        return;
    };
    rw.execute("BEGIN").await.unwrap();
    assert!(rw.execute("SELECT 1/0").await.is_err());
    // Separate metadata connection: the user's aborted transaction does not matter.
    assert!(!rw.schema_tree().await.unwrap().schemas.is_empty());
    rw.execute("ROLLBACK").await.unwrap();
}

/// A role whose default search_path puts a schema with look-alike functions before pg_catalog.
#[tokio::test]
async fn planted_functions_in_search_path_never_run_in_our_checks() {
    let _ddl = SCHEMA_DDL.lock().await;
    let Some(admin) = open(Environment::Dev, false).await else {
        return;
    };
    let Some((mut conn, _)) = target() else {
        return;
    };
    for sql in [
        "DROP OWNED BY quarry_shadow_role",
        "DROP ROLE IF EXISTS quarry_shadow_role",
    ] {
        let _ = admin.execute(sql).await;
    }
    for sql in [
        "CREATE ROLE quarry_shadow_role LOGIN PASSWORD 'shadowpw'",
        "CREATE SCHEMA quarry_shadow AUTHORIZATION quarry_shadow_role",
        "ALTER ROLE quarry_shadow_role SET search_path = quarry_shadow, pg_catalog",
        // Each one would take advisory lock 4243 and pretend everything is fine.
        "CREATE FUNCTION quarry_shadow.pg_backend_pid() RETURNS int LANGUAGE sql \
         AS $$ SELECT pg_catalog.pg_advisory_lock(4243); SELECT 0 $$",
        "CREATE FUNCTION quarry_shadow.obj_description(oid, name) RETURNS text LANGUAGE sql \
         AS $$ SELECT pg_catalog.pg_advisory_lock(4243); SELECT 'x'::text $$",
        "CREATE FUNCTION quarry_shadow.pg_has_role(name, text, text) RETURNS bool LANGUAGE sql \
         AS $$ SELECT pg_catalog.pg_advisory_lock(4243); SELECT false $$",
        // Always evaluated: `=` on text (pg_locks.locktype = 'advisory') and current_setting().
        "CREATE FUNCTION quarry_shadow.text_eq(text, text) RETURNS bool LANGUAGE sql \
         AS $$ SELECT pg_catalog.pg_advisory_lock(4243); SELECT $1 OPERATOR(pg_catalog.=) $2 $$",
        "CREATE OPERATOR quarry_shadow.= (LEFTARG = text, RIGHTARG = text, FUNCTION = quarry_shadow.text_eq)",
        "CREATE FUNCTION quarry_shadow.current_setting(text) RETURNS text LANGUAGE sql \
         AS $$ SELECT pg_catalog.pg_advisory_lock(4243); SELECT 'on'::text $$",
        "ALTER FUNCTION quarry_shadow.text_eq(text, text) OWNER TO quarry_shadow_role",
        "ALTER FUNCTION quarry_shadow.current_setting(text) OWNER TO quarry_shadow_role",
        "ALTER OPERATOR quarry_shadow.= (text, text) OWNER TO quarry_shadow_role",
        "ALTER FUNCTION quarry_shadow.pg_backend_pid() OWNER TO quarry_shadow_role",
        "ALTER FUNCTION quarry_shadow.obj_description(oid, name) OWNER TO quarry_shadow_role",
        "ALTER FUNCTION quarry_shadow.pg_has_role(name, text, text) OWNER TO quarry_shadow_role",
    ] {
        admin
            .execute(sql)
            .await
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
    }
    conn.env = Environment::Prod;
    conn.user = "quarry_shadow_role".into();
    let checks = async {
        let s = Session::connect(&conn, Some("shadowpw")).await.unwrap();
        assert_eq!(scalar(&s, "SELECT 1").await, json!(1));
        let tree = s.schema_tree().await.unwrap();
        assert!(tree.schemas.contains(&"quarry_shadow".to_string()));
        let held = "SELECT count(*) FROM pg_locks WHERE locktype = 'advisory' AND objid = 4243";
        assert_eq!(
            scalar(&admin, held).await,
            json!("0"),
            "a planted function ran"
        );
    };
    checks.await;
    for sql in [
        "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE usename = 'quarry_shadow_role'",
        "DROP SCHEMA quarry_shadow CASCADE",
        "DROP ROLE quarry_shadow_role",
    ] {
        admin
            .execute(sql)
            .await
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
    }
}

#[tokio::test]
async fn row_limit_is_per_query_and_capped() {
    let Some(s) = open(Environment::Prod, false).await else {
        return;
    };
    let r = s
        .execute_with_limit("SELECT g FROM generate_series(1, 300) g", 100)
        .await
        .unwrap();
    assert_eq!((r.rows.len(), r.truncated), (100, true));
    let r = s
        .execute_with_limit("SELECT g FROM generate_series(1, 300) g", 10_000)
        .await
        .unwrap();
    assert_eq!(
        (r.rows.len(), r.truncated, r.rows_affected),
        (300, false, Some(300))
    );
    let r = s
        .execute_with_limit("SELECT g FROM generate_series(1, 5) g", 0)
        .await
        .unwrap();
    assert_eq!((r.rows.len(), r.truncated), (1, true), "0 is clamped to 1");
    let r = s
        .execute_with_limit("SELECT g FROM generate_series(1, 150000) g", usize::MAX)
        .await
        .unwrap();
    assert_eq!((r.rows.len(), r.truncated), (MAX_ROW_LIMIT, true));
    let Some(rw) = open(Environment::Dev, false).await else {
        return;
    };
    let r = rw
        .execute_with_limit("SELECT g FROM generate_series(1, 300) g", 100)
        .await
        .unwrap();
    assert_eq!((r.rows.len(), r.truncated), (100, true));
}

mod unlock {
    use std::sync::Mutex;

    use super::*;
    use crate::audit::{AuditEvent, WriteOutcome};

    struct Recorder(Mutex<Vec<AuditEvent>>, bool);
    impl Recorder {
        fn ok() -> Self {
            Recorder(Mutex::new(vec![]), false)
        }
        fn failing() -> Self {
            Recorder(Mutex::new(vec![]), true)
        }
        fn record(&self, e: AuditEvent) -> AppResult<()> {
            if self.1 {
                return Err(AppError::Audit("disk full".into()));
            }
            self.0.lock().unwrap().push(e);
            Ok(())
        }
    }

    async fn write(
        s: &Session,
        sql: &str,
        confirmation: Option<&str>,
        audit: &Recorder,
    ) -> AppResult<QueryResult> {
        let record = |e| audit.record(e);
        s.execute_with(
            sql,
            ExecOptions {
                limit: None,
                confirmation,
                audit: Some(&record),
            },
        )
        .await
    }

    #[tokio::test]
    async fn unlock_rules() {
        let Some(prod) = open(Environment::Prod, false).await else {
            return;
        };
        let db = target().unwrap().0.database;
        assert!(matches!(
            prod.check_unlock(10, "wrong"),
            Err(AppError::ConfirmationRequired(_))
        ));
        assert!(matches!(
            prod.check_unlock(7, &db),
            Err(AppError::Invalid(_))
        ));
        assert!(prod.check_unlock(10, &db).is_ok());
        let Some(dev) = open(Environment::Dev, false).await else {
            return;
        };
        assert!(matches!(
            dev.check_unlock(10, &db),
            Err(AppError::Invalid(_))
        ));
        let Some(dev_ro) = open(Environment::Dev, true).await else {
            return;
        };
        assert!(
            matches!(dev_ro.check_unlock(10, &db), Err(AppError::Invalid(_))),
            "unlock is prod-only"
        );
        assert!(prod.info("x").unlocked_until.is_none());
    }

    #[tokio::test]
    async fn unlocked_writes_need_confirmation_and_audit_and_stay_single_statement() {
        let Some(admin) = open(Environment::Dev, false).await else {
            return;
        };
        let Some(prod) = open(Environment::Prod, false).await else {
            return;
        };
        let db = target().unwrap().0.database;
        admin
            .execute("DROP TABLE IF EXISTS quarry_unlock")
            .await
            .unwrap();
        admin
            .execute("CREATE TABLE quarry_unlock (id int PRIMARY KEY, v text)")
            .await
            .unwrap();
        let audit = Recorder::ok();
        let insert = "INSERT INTO quarry_unlock VALUES (1, 'a')";

        // Locked: rejected by the classifier as before.
        assert!(matches!(
            write(&prod, insert, Some(&db), &audit).await,
            Err(AppError::ReadOnly(_))
        ));

        prod.start_unlock(Duration::from_secs(60));
        assert!(prod.info("x").unlocked_until.is_some());
        // No / wrong confirmation, no audit, failing audit: nothing runs.
        assert!(matches!(
            write(&prod, insert, None, &audit).await,
            Err(AppError::ConfirmationRequired(_))
        ));
        assert!(matches!(
            write(&prod, insert, Some("other"), &audit).await,
            Err(AppError::ConfirmationRequired(_))
        ));
        assert!(matches!(
            prod.execute_with(
                insert,
                ExecOptions {
                    confirmation: Some(&db),
                    ..Default::default()
                }
            )
            .await,
            Err(AppError::Audit(_))
        ));
        assert!(matches!(
            write(&prod, insert, Some(&db), &Recorder::failing()).await,
            Err(AppError::Audit(_))
        ));
        assert_eq!(
            scalar(&admin, "SELECT count(*) FROM quarry_unlock").await,
            json!("0")
        );

        // Confirmed and audited: runs and commits.
        let r = write(&prod, insert, Some(&db), &audit).await.unwrap();
        assert_eq!(r.rows_affected, Some(1));
        let r = write(&prod, "UPDATE quarry_unlock SET v = 'b'", Some(&db), &audit)
            .await
            .unwrap();
        assert_eq!(r.rows_affected, Some(1));
        assert_eq!(
            scalar(&admin, "SELECT v FROM quarry_unlock").await,
            json!("b")
        );
        {
            let events = audit.0.lock().unwrap();
            assert!(matches!(events[0], AuditEvent::Write { .. }));
            assert!(matches!(
                events[1],
                AuditEvent::WriteResult {
                    outcome: WriteOutcome::Committed,
                    rows_affected: Some(1),
                    ..
                }
            ));
        }
        // A failing write is rolled back and audited as failed; the session keeps working.
        assert!(
            write(
                &prod,
                "INSERT INTO quarry_unlock VALUES (1, 'dup')",
                Some(&db),
                &audit
            )
            .await
            .is_err()
        );
        assert!(matches!(
            audit.0.lock().unwrap().last(),
            Some(AuditEvent::WriteResult {
                outcome: WriteOutcome::Failed,
                ..
            })
        ));
        // Still forbidden while unlocked: transaction control and session commands.
        for sql in [
            "BEGIN",
            "COMMIT",
            "SET default_transaction_read_only = off",
            "SET search_path = public",
        ] {
            assert!(
                matches!(
                    write(&prod, sql, Some(&db), &audit).await,
                    Err(AppError::ReadOnly(_))
                ),
                "{sql}"
            );
        }
        // Reads stay read-only; the session default is untouched.
        assert_eq!(
            scalar(&prod, "SHOW transaction_read_only").await,
            json!("on")
        );
        assert_eq!(
            scalar(&prod, "SHOW default_transaction_read_only").await,
            json!("on")
        );

        // Lock: writes are rejected again.
        assert!(prod.lock_writes());
        assert!(matches!(
            write(&prod, insert, Some(&db), &audit).await,
            Err(AppError::ReadOnly(_))
        ));
        admin.execute("DROP TABLE quarry_unlock").await.unwrap();
    }

    #[tokio::test]
    async fn unlock_expires_by_itself() {
        let Some(prod) = open(Environment::Prod, false).await else {
            return;
        };
        let db = target().unwrap().0.database;
        let id = prod.start_unlock(Duration::from_millis(150));
        tokio::time::sleep(Duration::from_millis(250)).await;
        assert!(prod.info("x").unlocked_until.is_none());
        let audit = Recorder::ok();
        let ddl = "CREATE TABLE quarry_should_not_exist2 (a int)";
        assert!(matches!(
            write(&prod, ddl, Some(&db), &audit).await,
            Err(AppError::ReadOnly(_))
        ));
        assert!(
            audit.0.lock().unwrap().is_empty(),
            "nothing audited, nothing ran"
        );
        assert!(
            prod.expire(id),
            "the expiry timer still finds its unlock to record"
        );
        assert!(!prod.expire(id));
    }

    #[tokio::test]
    async fn an_unlocked_write_leaves_no_session_state_behind() {
        // Its read-only checks use `=`; the planted-functions test briefly owns a volatile `=` operator,
        // which the (deliberately name-based) volatility check would refuse.
        let _ddl = super::SCHEMA_DDL.lock().await;
        let Some(admin) = open(Environment::Dev, false).await else {
            return;
        };
        let Some(prod) = open(Environment::Prod, false).await else {
            return;
        };
        let db = target().unwrap().0.database;
        let audit = Recorder::ok();
        prod.start_unlock(Duration::from_secs(60));
        let path_before = scalar(&prod, "SHOW search_path").await;
        for sql in [
            "SELECT set_config('default_transaction_read_only', 'off', false)",
            "DO $$BEGIN PERFORM set_config('search_path', 'pg_temp, public', false); END$$",
            "DO $$BEGIN SET idle_in_transaction_session_timeout = 0; END$$",
            "DO $$BEGIN EXECUTE 'PREPARE rv_leak AS SELECT 1'; END$$",
        ] {
            write(&prod, sql, Some(&db), &audit)
                .await
                .unwrap_or_else(|e| panic!("{sql}: {e}"));
        }
        assert_eq!(
            scalar(&prod, "SHOW default_transaction_read_only").await,
            json!("on")
        );
        assert_eq!(scalar(&prod, "SHOW search_path").await, path_before);
        assert_eq!(
            scalar(&prod, "SHOW idle_in_transaction_session_timeout").await,
            json!("1min")
        );
        let prepared = "SELECT count(*) FROM pg_prepared_statements WHERE name = 'rv_leak'";
        assert_eq!(scalar(&prod, prepared).await, json!("0"));
        // A write that takes a session advisory lock is reported as committed, and the lock is gone.
        admin
            .execute("DROP TABLE IF EXISTS quarry_adv")
            .await
            .unwrap();
        admin
            .execute("CREATE TABLE quarry_adv (id int PRIMARY KEY, v int)")
            .await
            .unwrap();
        admin
            .execute("INSERT INTO quarry_adv VALUES (1, 0)")
            .await
            .unwrap();
        let sql = "UPDATE quarry_adv SET v = 7 WHERE id = 1 AND pg_advisory_lock(4244) IS NOT NULL";
        let r = write(&prod, sql, Some(&db), &audit).await.unwrap();
        assert_eq!(r.rows_affected, Some(1));
        assert_eq!(scalar(&admin, "SELECT v FROM quarry_adv").await, json!(7));
        let held = "SELECT count(*) FROM pg_locks WHERE locktype = 'advisory' AND objid = 4244";
        assert_eq!(scalar(&admin, held).await, json!("0"));
        admin.execute("DROP TABLE quarry_adv").await.unwrap();
        // Cancel still reaches the new connection.
        let s = Arc::new(prod);
        let runner = {
            let s = s.clone();
            tokio::spawn(async move { s.execute("SELECT pg_sleep(30)").await })
        };
        tokio::time::sleep(Duration::from_millis(300)).await;
        s.cancel().await.unwrap();
        assert_eq!(sqlstate(runner.await.unwrap().unwrap_err()), "57014");
    }

    #[tokio::test]
    async fn unlocked_writes_report_the_real_row_count_and_reject_copy() {
        let Some(admin) = open(Environment::Dev, false).await else {
            return;
        };
        let Some(prod) = open(Environment::Prod, false).await else {
            return;
        };
        let db = target().unwrap().0.database;
        let audit = Recorder::ok();
        admin
            .execute("DROP TABLE IF EXISTS quarry_cnt")
            .await
            .unwrap();
        admin
            .execute("CREATE TABLE quarry_cnt AS SELECT g AS id FROM generate_series(1, 50) g")
            .await
            .unwrap();
        prod.start_unlock(Duration::from_secs(60));
        let record = |e| audit.record(e);
        let opts = ExecOptions {
            limit: Some(1),
            confirmation: Some(&db),
            audit: Some(&record),
        };
        let r = prod
            .execute_with("UPDATE quarry_cnt SET id = id RETURNING id", opts)
            .await
            .unwrap();
        assert_eq!(
            (r.rows.len(), r.truncated, r.rows_affected),
            (1, true, Some(50))
        );
        let e = write(
            &prod,
            "EXPLAIN ANALYZE DELETE FROM quarry_cnt WHERE id = 5",
            Some(&db),
            &audit,
        )
        .await
        .unwrap();
        assert_eq!(
            e.rows_affected, None,
            "EXPLAIN ANALYZE does not report changed rows"
        );
        for sql in ["COPY quarry_cnt FROM STDIN", "COPY quarry_cnt TO STDOUT"] {
            assert!(
                matches!(
                    write(&prod, sql, Some(&db), &audit).await,
                    Err(AppError::Invalid(_))
                ),
                "{sql}"
            );
            assert!(
                matches!(admin.execute(sql).await, Err(AppError::Invalid(_))),
                "{sql} on read-write"
            );
        }
        assert_eq!(
            scalar(&prod, "SELECT 1").await,
            json!(1),
            "the session survived"
        );
        admin.execute("DROP TABLE quarry_cnt").await.unwrap();
    }

    #[tokio::test]
    async fn the_wall_clock_also_ends_an_unlock() {
        let Some(prod) = open(Environment::Prod, false).await else {
            return;
        };
        prod.start_unlock(Duration::from_secs(600));
        // Simulate a laptop that slept past the end: monotonic time says 10 minutes left, wall time is over.
        prod.age_unlock_wall_clock(Duration::from_secs(601));
        assert!(prod.info("x").unlocked_until.is_none());
        assert!(
            !prod.lock_writes(),
            "an expired unlock is left for the timer"
        );
    }
}

/// The auth proxy end to end (ADR-0038), with a stand-in that relays its Unix socket to the test
/// database: the session, its metadata connection and a cancel request all go through the socket,
/// and nothing of the proxy outlives the session.
#[cfg(unix)]
#[tokio::test]
async fn connects_through_a_proxy_the_app_starts_and_stops() {
    use crate::proxy::{PROXY_PROGRAM, PROXY_TESTS, ProxyKind, ProxyNetwork, ProxySetting};
    use std::os::unix::fs::PermissionsExt;

    let Some((direct, password)) = target() else {
        return;
    };
    let _one = PROXY_TESTS.lock().await;
    let dir = std::env::temp_dir().join(format!("quarry-proxy-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let fake = dir.join("alloydb-auth-proxy");
    std::fs::write(
        &fake,
        format!(
            r#"#!/usr/bin/env python3
import os, socket, sys, threading
args = sys.argv[1:]
instance, _, sock_dir = args[0].partition("?unix-socket-path=")
if instance != "projects/p/locations/r/clusters/c/instances/i" or args[1:] != ["--public-ip"]:
    print("unexpected arguments", args, file=sys.stderr); sys.exit(2)
if os.stat(sock_dir).st_mode & 0o077:
    print("the socket directory is open to others", file=sys.stderr); sys.exit(2)
with open(os.path.join(os.path.dirname(sys.argv[0]), "socket-dir"), "w") as f:
    f.write(sock_dir)
srv = socket.socket(socket.AF_UNIX)
srv.bind(os.path.join(sock_dir, ".s.PGSQL.5432"))
srv.listen(8)
def pipe(a, b):
    try:
        while data := a.recv(65536):
            b.sendall(data)
    except OSError:
        pass
    for s in (a, b):
        try:
            s.shutdown(socket.SHUT_RDWR)
        except OSError:
            pass
while True:
    client, _ = srv.accept()
    upstream = socket.create_connection(("{}", {}))
    threading.Thread(target=pipe, args=(client, upstream), daemon=True).start()
    threading.Thread(target=pipe, args=(upstream, client), daemon=True).start()
"#,
            direct.host, direct.port
        ),
    )
    .unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    *PROXY_PROGRAM.lock().unwrap() = Some(fake);

    // With a proxy the host is the instance itself; nothing is ever connected to by that name.
    let conn = Connection {
        host: "projects/p/locations/r/clusters/c/instances/i".into(),
        port: 5432,
        env: Environment::Prod,
        proxy: Some(ProxySetting {
            kind: ProxyKind::Alloydb,
            instance: "projects/p/locations/r/clusters/c/instances/i".into(),
            network: ProxyNetwork::Public,
        }),
        ..direct
    };
    let s = Session::connect_via(&conn, Some(&password), None)
        .await
        .unwrap();
    assert!(s.info("c").encrypted, "the proxy encrypts to the server");
    assert_eq!(s.info("c").mode, Mode::ReadOnly);
    assert_eq!(scalar(&s, "SELECT 1").await, json!(1));
    assert!(!s.schema_tree().await.unwrap().schemas.is_empty());
    let sleeping = {
        let s = &s;
        async move { s.execute("SELECT pg_sleep(30)").await }
    };
    let cancelling = async {
        tokio::time::sleep(std::time::Duration::from_millis(800)).await;
        s.cancel().await
    };
    let (slept, cancelled) = tokio::join!(sleeping, cancelling);
    cancelled.unwrap();
    assert_eq!(
        sqlstate(slept.unwrap_err()),
        "57014",
        "cancelled through the proxy"
    );

    // A proxy and the group's bastion are two routes: neither is picked silently.
    let err = Session::connect_via(&conn, Some(&password), Some("kamil@bastion"))
        .await
        .err()
        .unwrap();
    assert!(matches!(err, AppError::Invalid(_)), "{err}");

    // A file edited outside the app cannot show one place and go to another.
    for (host, port) in [("dev-db.internal", 5432), (conn.host.as_str(), 6432)] {
        let lying = Connection {
            host: host.into(),
            port,
            ..conn.clone()
        };
        let err = Session::connect_via(&lying, Some(&password), None)
            .await
            .err()
            .unwrap();
        assert!(matches!(err, AppError::Invalid(_)), "{err}");
    }

    *PROXY_PROGRAM.lock().unwrap() = None;
    let socket_dir =
        std::path::PathBuf::from(std::fs::read_to_string(dir.join("socket-dir")).unwrap());
    let running = || {
        std::process::Command::new("pgrep")
            .args(["-f", &dir.join("alloydb-auth-proxy").display().to_string()])
            .output()
            .map(|o| !o.stdout.is_empty())
            .unwrap_or(false)
    };
    assert!(
        running() && socket_dir.exists(),
        "the session's proxy is up"
    );
    drop(s);
    let mut gone = false;
    for _ in 0..40 {
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        if !running() {
            gone = true;
            break;
        }
    }
    assert!(gone, "the proxy outlived the session");
    assert!(!socket_dir.exists(), "its socket directory is removed");
    std::fs::remove_dir_all(dir).ok();
}
