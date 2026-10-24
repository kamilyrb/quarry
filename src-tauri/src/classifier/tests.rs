use super::*;
use StatementKind::*;

fn kinds(sql: &str) -> Vec<StatementKind> {
    classify(sql)
        .unwrap_or_else(|e| panic!("{sql}: {e}"))
        .iter()
        .map(|s| s.kind)
        .collect()
}

fn kind(sql: &str) -> StatementKind {
    let k = kinds(sql);
    assert_eq!(k.len(), 1, "{sql}");
    k[0]
}

fn risks(sql: &str) -> Vec<Risk> {
    classify(sql).unwrap().remove(0).risks
}

fn assert_rejected(sql: &str) {
    assert!(
        check_read_only(sql).is_err(),
        "must be rejected in read-only mode: {sql}"
    );
}

#[test]
fn plain_reads() {
    for sql in [
        "SELECT 1",
        "select * from users where id = 1",
        "VALUES (1), (2)",
        "TABLE users",
        "WITH t AS (SELECT 1) SELECT * FROM t",
        "WITH RECURSIVE r(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r WHERE n < 5) SELECT * FROM r",
        "SELECT a FROM t UNION SELECT b FROM u",
        "SHOW search_path",
        "SHOW ALL",
        "EXPLAIN SELECT * FROM users",
        "EXPLAIN (FORMAT JSON) SELECT 1",
        "EXPLAIN (ANALYZE false) SELECT 1",
        "EXPLAIN (ANALYZE off, COSTS) SELECT 1",
        "EXPLAIN ANALYZE SELECT 1",
        "COPY users TO STDOUT",
        "COPY (SELECT * FROM users) TO STDOUT WITH (FORMAT csv)",
        "SELECT count(*), now(), lower(name) FROM users GROUP BY 3",
        "SELECT pg_sleep(0)",
    ] {
        assert_eq!(kind(sql), Read, "{sql}");
        assert!(check_read_only(sql).is_ok(), "{sql}");
    }
}

#[test]
fn dml_is_write() {
    for sql in [
        "INSERT INTO t VALUES (1)",
        "UPDATE t SET a = 1 WHERE id = 2",
        "DELETE FROM t WHERE id = 2",
        "MERGE INTO t USING s ON t.id = s.id WHEN MATCHED THEN DELETE",
        "TRUNCATE t",
        "COPY t FROM STDIN",
        "COPY t FROM '/tmp/x.csv'",
        "COPY t TO '/tmp/x.csv'",
        "COPY t TO PROGRAM 'rm -rf /'",
        "DO $$ BEGIN DELETE FROM t; END $$",
        "CALL do_things()",
        "EXECUTE my_plan(1)",
        "LOCK TABLE t IN ACCESS EXCLUSIVE MODE",
        "NOTIFY chan, 'x'",
    ] {
        assert_eq!(kind(sql), Write, "{sql}");
        assert_rejected(sql);
    }
}

#[test]
fn ddl_and_admin() {
    for sql in [
        "CREATE TABLE t (id int)",
        "ALTER TABLE t ADD COLUMN x int",
        "DROP TABLE t",
        "DROP DATABASE prod",
        "CREATE INDEX ON t (a)",
        "GRANT ALL ON t TO public",
        "REVOKE SELECT ON t FROM bob",
        "COMMENT ON TABLE t IS 'x'",
        "VACUUM FULL t",
        "ANALYZE t",
        "REINDEX TABLE t",
        "CLUSTER t",
        "REFRESH MATERIALIZED VIEW mv",
        "CHECKPOINT",
        "CREATE TABLE t2 AS SELECT * FROM t",
        "SELECT * INTO t2 FROM t",
        "CREATE FUNCTION f() RETURNS int LANGUAGE sql AS 'SELECT 1'",
        "ALTER SYSTEM SET work_mem = '1GB'",
        "CREATE EXTENSION dblink",
        "SECURITY LABEL ON TABLE t IS 'x'",
        "IMPORT FOREIGN SCHEMA s FROM SERVER srv INTO public",
    ] {
        assert_eq!(kind(sql), Ddl, "{sql}");
        assert_rejected(sql);
    }
}

#[test]
fn transaction_and_session_statements_are_rejected() {
    for (sql, expected) in [
        ("BEGIN", TxControl),
        ("START TRANSACTION READ WRITE", TxControl),
        ("COMMIT", TxControl),
        ("ROLLBACK", TxControl),
        ("SAVEPOINT a", TxControl),
        ("PREPARE TRANSACTION 'x'", TxControl),
        ("SET default_transaction_read_only = off", Session),
        (
            "SET SESSION CHARACTERISTICS AS TRANSACTION READ WRITE",
            Session,
        ),
        ("SET TRANSACTION READ WRITE", Session),
        ("SET LOCAL transaction_read_only = off", Session),
        ("RESET ALL", Session),
        ("SET ROLE postgres", Session),
        ("SET SESSION AUTHORIZATION postgres", Session),
        ("DISCARD ALL", Session),
        ("LISTEN chan", Session),
        ("PREPARE p AS SELECT 1", Session),
        ("DEALLOCATE ALL", Session),
        ("DECLARE c CURSOR FOR SELECT 1", Session),
        ("FETCH 10 FROM c", Session),
        ("LOAD 'plugin'", Session),
    ] {
        assert_eq!(kind(sql), expected, "{sql}");
        assert_rejected(sql);
    }
}

#[test]
fn bypass_hidden_dml() {
    for sql in [
        // Data-modifying CTEs
        "WITH d AS (DELETE FROM t RETURNING *) SELECT * FROM d",
        "WITH u AS (UPDATE t SET a = 1 RETURNING *) SELECT count(*) FROM u",
        "WITH i AS (INSERT INTO t VALUES (1) RETURNING id) SELECT id FROM i",
        "WITH x AS (SELECT 1), d AS (DELETE FROM t) SELECT * FROM x",
        // EXPLAIN ANALYZE executes the statement
        "EXPLAIN ANALYZE DELETE FROM t",
        "EXPLAIN (ANALYZE) UPDATE t SET a = 1",
        "EXPLAIN (ANALYZE true, BUFFERS) INSERT INTO t VALUES (1)",
        "EXPLAIN (ANALYZE 1) DELETE FROM t",
        "EXPLAIN (ANALYZE on) DELETE FROM t",
        "EXPLAIN ANALYZE WITH d AS (DELETE FROM t RETURNING 1) SELECT * FROM d",
        "EXPLAIN ANALYZE SELECT nextval('s')",
        // COPY of a modifying query
        "COPY (DELETE FROM t RETURNING *) TO STDOUT",
        // Row locks
        "SELECT * FROM t FOR UPDATE",
        "SELECT * FROM t FOR NO KEY UPDATE SKIP LOCKED",
        "SELECT * FROM (SELECT * FROM t FOR SHARE) s",
        "SELECT * FROM t WHERE id IN (SELECT id FROM u FOR UPDATE)",
    ] {
        assert_ne!(kind(sql), Read, "{sql}");
        assert_rejected(sql);
    }
}

#[test]
fn bypass_side_effect_functions() {
    for sql in [
        "SELECT nextval('seq')",
        "SELECT setval('seq', 1)",
        "SELECT pg_catalog.setval('seq', 1)",
        "SELECT \"nextval\"('seq')",
        "SELECT NEXTVAL('seq')",
        "SELECT set_config('default_transaction_read_only', 'off', false)",
        "SELECT pg_terminate_backend(123)",
        "SELECT pg_cancel_backend(pid) FROM pg_stat_activity",
        "SELECT pg_reload_conf()",
        "SELECT lo_import('/etc/passwd')",
        "SELECT lo_unlink(1)",
        "SELECT dblink_exec('host=x', 'DELETE FROM t')",
        "SELECT * FROM dblink('host=x', 'DELETE FROM t RETURNING 1') AS r(x int)",
        "SELECT pg_advisory_lock(1)",
        "SELECT pg_try_advisory_xact_lock(1)",
        "SELECT pg_notify('c', 'x')",
        "SELECT pg_stat_reset()",
        "SELECT pg_create_logical_replication_slot('s', 'pgoutput')",
        "SELECT pg_logical_slot_get_changes('s', NULL, NULL)",
        "SELECT 1 WHERE nextval('s') > 0",
        "SELECT * FROM t ORDER BY (SELECT nextval('s'))",
        "SELECT coalesce(NULL, pg_terminate_backend(1))",
        "WITH x AS (SELECT setval('s', 1)) SELECT * FROM x",
        "VALUES (nextval('s'))",
        "COPY (SELECT nextval('s')) TO STDOUT",
        // Found in db-safety review: functions that execute a query string, and missing built-ins.
        "SELECT query_to_xml('SELECT pg_terminate_backend(123)', true, false, '')",
        "SELECT query_to_xml_and_xmlschema('SELECT setval(''s'',1)', true, false, '')",
        "SELECT table_to_xml('t', true, false, '')",
        "SELECT cursor_to_xml('c', 1, true, false, '')",
        "SELECT schema_to_xml('public', true, false, '')",
        "SELECT database_to_xml(true, false, '')",
        "SELECT * FROM ts_stat('SELECT nextval(''s'')::text::tsvector')",
        "SELECT ts_rewrite('a'::tsquery, 'SELECT t, s FROM aliases')",
        "SELECT brin_summarize_new_values('idx')",
        "SELECT gin_clean_pending_list('idx')",
        "SELECT pg_truncate_visibility_map('t')",
        "SELECT heap_force_kill('t', ARRAY['(0,1)']::tid[])",
        "SELECT pg_stat_statements_reset()",
        "SELECT pg_buffercache_evict(1)",
        "SELECT pg_prewarm('t')",
        "SELECT postgres_fdw_disconnect_all()",
        "SELECT pg_start_backup('x')",
        "SELECT pg_xlog_replay_pause()",
        "SELECT lowrite(0, 'x')",
        "SELECT setseed(0.5)",
    ] {
        assert_eq!(kind(sql), Write, "{sql}");
        assert!(
            classify(sql).unwrap()[0]
                .risks
                .contains(&Risk::SideEffectFunction),
            "{sql}"
        );
        assert_rejected(sql);
    }
}

#[test]
fn bypass_multi_statement() {
    for sql in [
        "SELECT 1; DELETE FROM t",
        "SELECT 1;SET default_transaction_read_only = off;SELECT 2",
        "COMMIT; DROP TABLE t",
        "ROLLBACK; BEGIN READ WRITE; UPDATE t SET a = 1",
        "SELECT 1 /* ; */ ; DELETE FROM t -- ;",
        "SELECT ';'; DELETE FROM t",
        "SELECT $$;$$; TRUNCATE t",
    ] {
        let k = kinds(sql);
        assert!(k.len() >= 2, "{sql}: {k:?}");
        assert!(k.iter().any(|k| *k != Read), "{sql}");
        assert_rejected(sql);
    }
}

#[test]
fn bypass_obfuscation() {
    for sql in [
        "  \n\tDeLeTe   FROM t",
        "/* SELECT */ DELETE FROM t",
        "-- SELECT\nDELETE FROM t",
        "/* nested /* comment */ still */ DELETE FROM t",
        "(SELECT 1) ; UPDATE t SET a = 1",
        "U&\"t\" ",
    ] {
        // Either it does not parse, or it is classified as non-read: both are rejected.
        assert_rejected(sql);
    }
}

#[test]
fn parse_errors_fail_closed() {
    for sql in [
        "SELEC 1",
        "SELECT * FROM",
        "SELECT 'unterminated",
        "DELETE",
        "SELECT 1; DELET FROM t",
        "SELECT $$ unterminated",
        "SELECT 1\0; DELETE FROM t",
    ] {
        assert!(classify(sql).is_err(), "{sql}");
        assert!(
            matches!(check_read_only(sql), Err(ReadOnlyViolation::Unparsable(_))),
            "{sql}"
        );
    }
}

#[test]
fn empty_input_has_no_statements() {
    assert_eq!(kinds(""), vec![]);
    assert_eq!(kinds("  -- just a comment\n/* and another */ ;"), vec![]);
}

#[test]
fn spans_point_at_statement_text() {
    let sql = "  SELECT 1 ;\n -- note\n DELETE FROM tëst WHERE a = 'ü'  ;  SHOW x";
    let stmts = classify(sql).unwrap();
    let texts: Vec<_> = stmts.iter().map(|s| s.text(sql)).collect();
    assert_eq!(
        texts,
        [
            "SELECT 1",
            "-- note\n DELETE FROM tëst WHERE a = 'ü'",
            "SHOW x"
        ]
    );
}

#[test]
fn violation_points_at_offending_statement() {
    let sql = "SELECT 1; UPDATE t SET a = 1";
    match check_read_only(sql) {
        Err(ReadOnlyViolation::NotRead { kind, start, end }) => {
            assert_eq!(kind, Write);
            assert_eq!(&sql[start..end], "UPDATE t SET a = 1");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn risk_flags() {
    assert_eq!(risks("UPDATE t SET a = 1"), vec![Risk::UpdateWithoutWhere]);
    assert_eq!(risks("DELETE FROM t"), vec![Risk::DeleteWithoutWhere]);
    assert_eq!(
        risks("DELETE FROM t USING u"),
        vec![Risk::DeleteWithoutWhere]
    );
    assert!(risks("UPDATE t SET a = 1 WHERE true").is_empty());
    assert!(risks("DELETE FROM t WHERE id = 1").is_empty());
    assert_eq!(risks("TRUNCATE t"), vec![Risk::Truncate]);
    assert_eq!(risks("DROP TABLE t"), vec![Risk::Drop]);
    assert_eq!(risks("DROP DATABASE d"), vec![Risk::Drop]);
    assert_eq!(risks("DROP ROLE r"), vec![Risk::Drop]);
    assert!(risks("SELECT 1").is_empty());
}

#[test]
fn plain_explain_of_write_is_read_but_keeps_warning() {
    assert_eq!(kind("EXPLAIN DELETE FROM t"), Read);
    assert_eq!(kind("EXPLAIN SELECT nextval('s')"), Read);
    assert_eq!(
        risks("EXPLAIN SELECT nextval('s')"),
        vec![Risk::SideEffectFunction]
    );
}

#[test]
fn serializes_for_frontend() {
    let json = serde_json::to_value(classify("DELETE FROM t").unwrap()).unwrap();
    assert_eq!(
        json,
        serde_json::json!([{ "kind": "write", "risks": ["delete-without-where"], "start": 0, "end": 13 }])
    );
    assert_eq!(serde_json::to_value(TxControl).unwrap(), "tx-control");
}

#[test]
fn collects_called_functions_and_operators() {
    let s = classify("SELECT public.f(1), g(x) + 1 FROM t WHERE a ||| b AND h(f(2)) > 0")
        .unwrap()
        .remove(0);
    assert_eq!(s.functions, ["a", "b", "f", "g", "h", "x"]);
    assert_eq!(s.operators, ["+", ">", "|||"]);
}

#[test]
fn collects_implicit_operators_attribute_calls_and_casts() {
    let c = |sql: &str| classify(sql).unwrap().remove(0);
    let all_cmp = ["<", "<=", "<>", "=", ">", ">="];
    assert_eq!(c("SELECT 1 BETWEEN 0 AND 2").operators, all_cmp);
    assert_eq!(c("SELECT 1 >= ANY (SELECT 1)").operators, [">="]);
    assert_eq!(c("SELECT 1 IN (SELECT 1)").operators, ["="]);
    assert_eq!(c("SELECT CASE 1 WHEN 2 THEN 3 END").operators, ["="]);
    assert_eq!(c("SELECT * FROM a JOIN b USING (k)").operators, ["="]);
    assert_eq!(c("SELECT * FROM a NATURAL JOIN b").operators, ["="]);
    assert!(
        c("SELECT t.kill FROM t")
            .functions
            .contains(&"kill".to_string())
    );
    assert!(
        c("SELECT (t).kill FROM t")
            .functions
            .contains(&"kill".to_string())
    );
    assert_eq!(
        c("SELECT 1::my_dom, CAST(2 AS s.my_ty)").types,
        ["my_dom", "my_ty"]
    );
}

#[test]
fn pg18_statistics_functions_are_side_effects() {
    for f in [
        "pg_restore_relation_stats",
        "pg_restore_attribute_stats",
        "pg_clear_relation_stats",
        "pg_clear_attribute_stats",
    ] {
        assert_eq!(kind(&format!("SELECT {f}()")), Write, "{f}");
    }
}

#[test]
fn flags_copy_stdio_and_sensitive_statements() {
    let c = |sql: &str| classify(sql).unwrap().remove(0);
    assert!(c("COPY t FROM STDIN").copy_stdio);
    assert!(c("COPY t TO STDOUT").copy_stdio);
    assert!(!c("COPY t TO '/tmp/x'").copy_stdio);
    for sql in [
        "ALTER ROLE app PASSWORD 'hunter2'",
        "CREATE USER u PASSWORD 'p'",
        "CREATE USER MAPPING FOR u SERVER s OPTIONS (password 'p')",
        "ALTER SERVER s OPTIONS (SET password 'p')",
        "CREATE SUBSCRIPTION sub CONNECTION 'password=p' PUBLICATION pub",
    ] {
        assert!(c(sql).sensitive, "{sql}");
    }
    assert!(!c("UPDATE t SET a = 'x'").sensitive);
    for sql in [
        "ALTER ROLE app SET app.api_key = 'k'",
        "ALTER DATABASE d SET app.k = 'k'",
        "ALTER SYSTEM SET app.k = 'k'",
        "SET app.api_key = 'k'",
        "SELECT dblink_connect('host=x password=k')",
        "SELECT crypt('k', gen_salt('bf'))",
        "SELECT public.pgp_sym_encrypt(data, 'k') FROM t",
    ] {
        assert!(c(sql).sensitive, "{sql}");
    }
}
