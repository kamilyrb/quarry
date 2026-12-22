use super::*;
use crate::classifier::Statement;

fn conn(env: Environment) -> Connection {
    Connection {
        id: format!("c-{env:?}"),
        name: format!("{env:?}").to_lowercase(),
        group: "g".into(),
        engine: Default::default(),
        env,
        host: "db.internal".into(),
        port: 5432,
        database: "app".into(),
        user: "kamil".into(),
        read_only: false,
        ca_cert: None,
        ai_access: Default::default(),
        proxy: None,
    }
}

fn ok(kind: StatementKind, rows: u64) -> AppResult<QueryResult> {
    Ok(QueryResult {
        statement: Statement {
            kind,
            risks: vec![],
            start: 0,
            end: 0,
            functions: vec![],
            operators: vec![],
            relations: vec![],
            types: vec![],
            copy_stdio: false,
            sensitive: false,
        },
        columns: vec![],
        rows: vec![],
        truncated: false,
        rows_affected: Some(rows),
        duration_ms: 7,
    })
}

fn store() -> (History, PathBuf) {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "quarry-history-{}-{}",
        std::process::id(),
        N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ));
    (History::new(&dir), dir)
}

fn all(h: &History) -> Vec<HistoryEntry> {
    h.list(None, None, None, Some(1000)).unwrap()
}

#[test]
fn production_and_staging_are_stored_masked() {
    let (h, dir) = store();
    for env in [Environment::Prod, Environment::Staging] {
        h.record(
            &conn(env),
            "SELECT * FROM users WHERE email = 'jane@x.com';",
            &ok(StatementKind::Read, 1),
        )
        .unwrap();
    }
    let e = all(&h);
    assert_eq!(e.len(), 2);
    for e in &e {
        assert!(e.masked);
        let sql = e.sql.as_deref().unwrap();
        assert!(!sql.contains("jane"), "{sql}");
    }
    let raw = std::fs::read(h.path()).unwrap();
    assert!(
        !raw.windows(4).any(|w| w == b"jane"),
        "no literal reaches the file"
    );
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn local_and_dev_keep_the_text_except_secrets() {
    let (h, dir) = store();
    let dev = conn(Environment::Dev);
    h.record(&dev, "SELECT 'jane'", &ok(StatementKind::Read, 1))
        .unwrap();
    h.record(
        &dev,
        "ALTER ROLE app PASSWORD 'hunter2'",
        &ok(StatementKind::Ddl, 0),
    )
    .unwrap();
    let e = all(&h);
    assert_eq!(e[1].sql.as_deref(), Some("SELECT 'jane'"));
    assert!(!e[1].masked);
    assert!(e[0].masked);
    assert!(!e[0].sql.as_deref().unwrap_or("").contains("hunter2"));
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn errors_keep_their_message_only_when_unmasked() {
    let (h, dir) = store();
    let err = || -> AppResult<QueryResult> {
        Err(AppError::Db {
            message: "duplicate key value (email)=(jane@x.com)".into(),
            sqlstate: Some("23505".into()),
            position: None,
        })
    };
    h.record(
        &conn(Environment::Prod),
        "INSERT INTO u VALUES ('jane@x.com')",
        &err(),
    )
    .unwrap();
    h.record(
        &conn(Environment::Local),
        "INSERT INTO u VALUES (1)",
        &err(),
    )
    .unwrap();
    let e = all(&h);
    assert_eq!(e[1].outcome, "error");
    assert_eq!(e[1].sqlstate.as_deref(), Some("23505"));
    assert_eq!(e[1].error, None);
    assert!(e[0].error.as_deref().unwrap().contains("duplicate key"));
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn outcomes_and_skipped_errors() {
    let (h, dir) = store();
    let c = conn(Environment::Prod);
    h.record(&c, "SELECT 1", &Err(AppError::NotConnected))
        .unwrap();
    assert!(all(&h).is_empty(), "nothing ran; the frontend retries");
    h.record(
        &c,
        "DELETE FROM t",
        &Err(AppError::VolatileFunction("f".into())),
    )
    .unwrap();
    h.record(&c, "SELECT pg_sleep(9)", &Err(AppError::Cancelled))
        .unwrap();
    let e = all(&h);
    assert_eq!(
        (e[1].outcome.as_str(), e[1].kind.as_deref()),
        ("blocked", Some("write"))
    );
    assert_eq!(e[0].outcome, "cancelled");
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn consecutive_repeats_fold_into_one_entry() {
    let (h, dir) = store();
    let c = conn(Environment::Dev);
    h.record(&c, "SELECT 1", &ok(StatementKind::Read, 1))
        .unwrap();
    h.record(&c, "SELECT 1;", &ok(StatementKind::Read, 3))
        .unwrap();
    h.record(
        &conn(Environment::Local),
        "SELECT 1",
        &ok(StatementKind::Read, 1),
    )
    .unwrap();
    h.record(&c, "SELECT 1", &ok(StatementKind::Read, 1))
        .unwrap();
    let e = all(&h);
    assert_eq!(e.iter().map(|e| e.runs).collect::<Vec<_>>(), [1, 1, 2]);
    assert_eq!(e[2].rows, Some(3));
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn search_filter_and_paging() {
    let (h, dir) = store();
    let c = conn(Environment::Dev);
    for i in 0..5 {
        h.record(
            &c,
            &format!("SELECT {i} AS n_{i}"),
            &ok(StatementKind::Read, 1),
        )
        .unwrap();
    }
    h.record(
        &conn(Environment::Local),
        "SELECT 'x_%'",
        &ok(StatementKind::Read, 1),
    )
    .unwrap();
    assert_eq!(h.list(Some("n_3"), None, None, None).unwrap().len(), 1);
    // `%` and `_` are literal characters, not wildcards.
    assert_eq!(h.list(Some("_%"), None, None, None).unwrap().len(), 1);
    assert_eq!(h.list(None, Some(&c.id), None, None).unwrap().len(), 5);
    let first = h.list(None, None, None, Some(2)).unwrap();
    let next = h.list(None, None, Some(first[1].id), Some(2)).unwrap();
    assert!(next[0].id < first[1].id);
    h.clear().unwrap();
    assert!(all(&h).is_empty());
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn oldest_entries_are_pruned() {
    let (h, dir) = store();
    let c = conn(Environment::Dev);
    h.with_db(|db| {
        db.execute(
            "INSERT INTO query_history (id, at, connection_id, connection_name, env, database,
                 sql, masked, truncated, outcome)
             VALUES (1, 'x', 'c', 'c', 'dev', 'd', 'old', 0, 0, 'ok')",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    h.with_db(|db| {
        db.execute(
            "INSERT INTO query_history (id, at, connection_id, connection_name, env, database,
                 sql, masked, truncated, outcome)
             VALUES (?1, 'x', 'c', 'c', 'dev', 'd', 'filler', 0, 0, 'ok')",
            [MAX_ENTRIES],
        )?;
        Ok(())
    })
    .unwrap();
    h.record(&c, "SELECT 1", &ok(StatementKind::Read, 1))
        .unwrap();
    let e = all(&h);
    assert!(e.iter().all(|e| e.sql.as_deref() != Some("old")));
    std::fs::remove_dir_all(dir).ok();
}

#[cfg(unix)]
#[test]
fn the_file_is_private() {
    use std::os::unix::fs::PermissionsExt;
    let (h, dir) = store();
    h.record(
        &conn(Environment::Dev),
        "SELECT 1",
        &ok(StatementKind::Read, 1),
    )
    .unwrap();
    let mode = std::fs::metadata(h.path()).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn relabelling_a_connection_as_production_masks_its_old_entries() {
    let (h, dir) = store();
    let mut c = conn(Environment::Dev);
    h.record(&c, "SELECT 'jane'", &ok(StatementKind::Read, 1))
        .unwrap();
    h.remask(&c).unwrap();
    assert_eq!(
        all(&h)[0].sql.as_deref(),
        Some("SELECT 'jane'"),
        "dev stays as it is"
    );
    c.env = Environment::Prod;
    h.remask(&c).unwrap();
    let e = &all(&h)[0];
    assert!(e.masked);
    assert_eq!(e.sql.as_deref(), Some("SELECT $1"));
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn mcp_entries_are_marked_and_an_old_file_gains_the_column() {
    let (h, dir) = store();
    // A file from before ADR-0034, without the source column.
    {
        std::fs::create_dir_all(&dir).unwrap();
        let db = rusqlite::Connection::open(h.path()).unwrap();
        db.execute_batch(
            "CREATE TABLE query_history (id INTEGER PRIMARY KEY, at TEXT NOT NULL,
                 connection_id TEXT NOT NULL, connection_name TEXT NOT NULL, env TEXT NOT NULL,
                 database TEXT NOT NULL, sql TEXT, masked INTEGER NOT NULL, truncated INTEGER NOT NULL,
                 kind TEXT, outcome TEXT NOT NULL, error_code TEXT, sqlstate TEXT, error TEXT,
                 rows INTEGER, duration_ms INTEGER, runs INTEGER NOT NULL DEFAULT 1);
             INSERT INTO query_history (at, connection_id, connection_name, env, database, sql,
                 masked, truncated, outcome) VALUES ('t', 'c', 'c', 'dev', 'app', 'SELECT 0', 0, 0, 'ok');",
        )
        .unwrap();
    }
    let conn = conn(Environment::Dev);
    h.record(&conn, "SELECT 1", &ok(StatementKind::Read, 1))
        .unwrap();
    let mcp = History::for_mcp(&dir);
    mcp.record(&conn, "SELECT 1", &ok(StatementKind::Read, 1))
        .unwrap();
    let entries = all(&h);
    let sources: Vec<&str> = entries.iter().map(|e| e.source.as_str()).collect();
    assert_eq!(
        sources,
        ["mcp", "console", "console"],
        "the same SQL from MCP is not folded into the console's"
    );
    let _ = std::fs::remove_dir_all(dir);
}
