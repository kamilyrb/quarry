//! Running a SELECT again: the next page of a result, and a full export straight to a file
//! (ADR-0027). Both re-execute the user's statement, so both always run it the way read-only
//! sessions run reads, even on read-write sessions: in a `READ ONLY` transaction, with verified
//! settings and the volatile-function check (ADR-0011), always rolled back. Writes and sequence
//! changes hidden in a "read" fail instead of happening again; a volatile call inside a function
//! mislabelled STABLE / IMMUTABLE can still run, as for any read-only read (reduced, not closed).

use std::io::{Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::Ordering;

use futures_util::{StreamExt, pin_mut};
use pg_query::NodeEnum;
use serde::{Deserialize, Serialize};

use super::{
    MAX_ROW_LIMIT, Mode, PINNED_SEARCH_PATH, QueryResult, READ_ONLY_LOCK_TIMEOUT,
    READ_ONLY_STATEMENT_TIMEOUT, Session, advisory_lock_check, check_volatile, run_read_only, show,
    verify_settings, with_running,
};
use crate::classifier::{self, Statement, StatementKind};
use crate::error::{AppError, AppResult};
use crate::xlsx::{XlsxColumn, XlsxWriter};
use tokio_postgres::types::Type;

use super::value::Cell;

/// A full export may read for a long time; reads in the console stop at 5 minutes. On production the
/// console's limit applies: an hour-long read holds its tables' locks (a migration queued behind it
/// would block everyone) and a snapshot that holds back vacuum (db-safety-reviewer).
const EXPORT_STATEMENT_TIMEOUT: &str = "1h";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExportFormat {
    Csv,
    Tsv,
    Json,
    Xlsx,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportSummary {
    pub path: String,
    pub bytes: u64,
    /// Exact for JSON and XLSX; `None` for CSV / TSV (values may hold line breaks).
    pub rows: Option<u64>,
}

/// Types the grid's decoder turns into a cell without losing anything (ADR-0030). Others (dates
/// out of chrono's range, `24:00`, arrays of bytea, geometric and range types, unknown types …) are
/// exported as PostgreSQL's own text.
fn decoded_exactly(ty: &Type) -> bool {
    matches!(
        *ty,
        Type::BOOL
            | Type::INT2
            | Type::INT4
            | Type::INT8
            | Type::FLOAT4
            | Type::FLOAT8
            | Type::NUMERIC
            | Type::TEXT
            | Type::VARCHAR
            | Type::BPCHAR
            | Type::NAME
            | Type::JSON
            | Type::JSONB
            | Type::UUID
    )
}

/// The single SELECT (or VALUES / TABLE) in `sql`, and its text. Anything else cannot be re-run safely
/// as a subquery.
fn select(sql: &str) -> AppResult<(Statement, String)> {
    let statements = classifier::classify(sql)
        .map_err(|classifier::ClassifyError::Parse(m)| AppError::Parse(m))?;
    let statement = match statements.as_slice() {
        [] => return Err(AppError::EmptyQuery),
        [one] => one.clone(),
        _ => return Err(AppError::MultipleStatements),
    };
    let text = statement.text(sql).to_owned();
    let is_select = pg_query::parse(&text).ok().is_some_and(|p| {
        matches!(
            p.protobuf
                .stmts
                .first()
                .and_then(|s| s.stmt.as_ref())
                .and_then(|s| s.node.as_ref()),
            Some(NodeEnum::SelectStmt(_))
        )
    });
    if statement.kind != StatementKind::Read || !is_select {
        return Err(AppError::Invalid(
            "only a SELECT can be paged or exported in full".into(),
        ));
    }
    Ok((statement, text))
}

/// The statement as a subquery. A line break before `)` ends a trailing `--` comment.
fn wrap(text: &str, outer: &str) -> String {
    outer.replace("{q}", &format!("(\n{text}\n)"))
}

impl Session {
    /// Rows `offset..offset + limit` of a SELECT, run again read-only.
    pub async fn fetch_page(&self, sql: &str, offset: u64, limit: usize) -> AppResult<QueryResult> {
        let (statement, text) = select(sql)?;
        let limit = limit.clamp(1, MAX_ROW_LIMIT);
        let wrapped = wrap(
            &text,
            &format!(
                "SELECT * FROM {{q}} AS socviewer_page OFFSET {offset} LIMIT {}",
                limit + 1
            ),
        );
        let epoch = self.cancel_epoch.load(Ordering::SeqCst);
        let mut guard = self.client.lock().await;
        if self.closed.load(Ordering::SeqCst) {
            *guard = None;
        }
        let client = guard.as_mut().ok_or(AppError::NotConnected)?;
        if self.cancel_epoch.load(Ordering::SeqCst) != epoch {
            return Err(AppError::Cancelled);
        }
        if self.mode == Mode::ReadWrite && super::estimate::in_user_transaction(client).await {
            return Err(AppError::Invalid(
                "a transaction is open in this session; commit or roll it back first".into(),
            ));
        }
        let flags = self.flags(epoch);
        let result = run_read_only(client, statement, &wrapped, limit, &flags).await;
        if result.is_err() && client.batch_execute("ROLLBACK").await.is_err() {
            *guard = None;
            return result;
        }
        match advisory_lock_check(client).await {
            Ok(None) => result,
            Ok(Some(released)) => Err(released),
            Err(e) => {
                *guard = None;
                Err(e)
            }
        }
    }

    /// Every row of a SELECT, run again read-only, streamed into `path` without holding the rows.
    /// CSV / TSV come from PostgreSQL's own `COPY … TO STDOUT`; JSON is an array of `row_to_json`;
    /// XLSX is a typed sheet (ADR-0030), zipped once the transaction has ended.
    pub async fn export_all(
        &self,
        sql: &str,
        format: ExportFormat,
        header: bool,
        path: &Path,
    ) -> AppResult<ExportSummary> {
        let (statement, text) = select(sql)?;
        let epoch = self.cancel_epoch.load(Ordering::SeqCst);
        let mut guard = self.client.lock().await;
        if self.closed.load(Ordering::SeqCst) {
            *guard = None;
        }
        let client = guard.as_mut().ok_or(AppError::NotConnected)?;
        if self.cancel_epoch.load(Ordering::SeqCst) != epoch {
            return Err(AppError::Cancelled);
        }
        if self.mode == Mode::ReadWrite && super::estimate::in_user_transaction(client).await {
            return Err(AppError::Invalid(
                "a transaction is open in this session; commit or roll it back first".into(),
            ));
        }
        let flags = self.flags(epoch);
        let mut file = crate::files::PrivateFile::create(path)?;
        let timeout = if self.prod {
            READ_ONLY_STATEMENT_TIMEOUT
        } else {
            EXPORT_STATEMENT_TIMEOUT
        };
        let result = async {
            let tx = client.build_transaction().read_only(true).start().await?;
            tx.batch_execute(&format!(
                "SET LOCAL standard_conforming_strings = on; \
                 SET LOCAL statement_timeout = '{timeout}'; \
                 SET LOCAL lock_timeout = '{READ_ONLY_LOCK_TIMEOUT}'"
            ))
            .await?;
            let user_path = show(&tx, "SHOW search_path").await?;
            tx.batch_execute(PINNED_SEARCH_PATH).await?;
            verify_settings(&tx, true).await?;
            check_volatile(&tx, &statement).await?;
            tx.execute(
                "SELECT pg_catalog.set_config('search_path', $1, true)",
                &[&user_path],
            )
            .await?;
            let summary = with_running(&flags, async {
                let mut bytes = 0u64;
                let mut xlsx = None;
                let mut write = |chunk: &[u8]| -> AppResult<()> {
                    file.write_all(chunk)?;
                    bytes += chunk.len() as u64;
                    Ok(())
                };
                let rows = match format {
                    ExportFormat::Csv | ExportFormat::Tsv => {
                        let delimiter = if format == ExportFormat::Tsv { "E'\\t'" } else { "','" };
                        let copy = wrap(
                            &text,
                            &format!(
                                "COPY {{q}} TO STDOUT WITH (FORMAT csv, HEADER {header}, DELIMITER {delimiter})"
                            ),
                        );
                        let stream = tx.copy_out(copy.as_str()).await?;
                        pin_mut!(stream);
                        while let Some(chunk) = stream.next().await {
                            write(&chunk?)?;
                        }
                        None
                    }
                    ExportFormat::Json => {
                        let query = wrap(
                            &text,
                            "SELECT pg_catalog.row_to_json(socviewer_row)::pg_catalog.text \
                             FROM {q} AS socviewer_row",
                        );
                        let stream = tx.query_raw(query.as_str(), std::iter::empty::<i32>()).await?;
                        pin_mut!(stream);
                        let mut n = 0u64;
                        write(b"[")?;
                        while let Some(row) = stream.next().await {
                            let row: String = row?.try_get(0)?;
                            write(if n == 0 { b"\n  " } else { b",\n  " })?;
                            write(row.as_bytes())?;
                            n += 1;
                        }
                        write(b"\n]\n")?;
                        Some(n)
                    }
                    ExportFormat::Xlsx => {
                        // Columns by position (names may repeat or be `?column?`); every type the
                        // grid's decoder does not hold exactly comes as the server's own text.
                        let probe = wrap(&text, "SELECT * FROM {q} AS socviewer_row");
                        let columns: Vec<XlsxColumn> = tx
                            .prepare(probe.as_str())
                            .await?
                            .columns()
                            .iter()
                            .map(|c| XlsxColumn {
                                name: c.name().to_owned(),
                                type_name: c.type_().name().to_owned(),
                                exact: decoded_exactly(c.type_()),
                            })
                            .collect();
                        let query = if columns.is_empty() {
                            probe
                        } else {
                            let alias = |i: usize| format!("socviewer_c{}", i + 1);
                            let list: Vec<String> = columns
                                .iter()
                                .enumerate()
                                .map(|(i, c)| {
                                    if c.exact {
                                        alias(i)
                                    } else {
                                        format!("{}::pg_catalog.text", alias(i))
                                    }
                                })
                                .collect();
                            let aliases: Vec<String> = (0..columns.len()).map(alias).collect();
                            wrap(
                                &text,
                                &format!(
                                    "SELECT {} FROM {{q}} AS socviewer_row({})",
                                    list.join(", "),
                                    aliases.join(", ")
                                ),
                            )
                        };
                        let mut sheet = XlsxWriter::new(columns)?;
                        let stream = tx.query_raw(query.as_str(), std::iter::empty::<i32>()).await?;
                        pin_mut!(stream);
                        let mut values = Vec::new();
                        while let Some(row) = stream.next().await {
                            let row = row?;
                            values.clear();
                            for i in 0..row.len() {
                                values.push(row.try_get::<_, Cell>(i)?.0);
                            }
                            sheet.push(&values)?;
                        }
                        xlsx = Some(sheet);
                        None
                    }
                };
                Ok::<_, AppError>((bytes, rows, xlsx))
            })
            .await?;
            tx.rollback().await?;
            Ok::<_, AppError>(summary)
        }
        .await;
        let (bytes, rows, xlsx) = match result {
            Ok(summary) => summary,
            Err(e) => {
                // Dropping `file` removes the partial data; the chosen path is untouched.
                if client.batch_execute("ROLLBACK").await.is_err() {
                    *guard = None;
                }
                return Err(e);
            }
        };
        match advisory_lock_check(client).await {
            Ok(None) => {}
            Ok(Some(released)) => return Err(released),
            Err(e) => {
                *guard = None;
                return Err(e);
            }
        }
        let Some(sheet) = xlsx else {
            file.commit()?;
            return Ok(ExportSummary {
                path: path.display().to_string(),
                bytes,
                rows,
            });
        };
        // The workbook is zipped after the transaction has ended (no snapshot or locks held while
        // it compresses) and off the async runtime. Stop pressed during the read still counts.
        drop(guard);
        if self.cancel_epoch.load(Ordering::SeqCst) != epoch {
            return Err(AppError::Cancelled);
        }
        let (bytes, rows) = tokio::task::spawn_blocking(move || -> AppResult<(u64, u64)> {
            let rows = sheet.finish(&mut file)?;
            let bytes = file.seek(SeekFrom::End(0))?;
            file.commit()?;
            Ok((bytes, rows))
        })
        .await
        .map_err(|e| AppError::Invalid(format!("the XLSX export stopped: {e}")))??;
        Ok(ExportSummary {
            path: path.display().to_string(),
            bytes,
            rows: Some(rows),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_single_select_is_re_run() {
        for sql in [
            "SELECT 1",
            "VALUES (1)",
            "TABLE t",
            "WITH x AS (SELECT 1) SELECT * FROM x",
        ] {
            assert!(select(sql).is_ok(), "{sql}");
        }
        for sql in [
            "SELECT 1; SELECT 2",
            "DELETE FROM t RETURNING *",
            "WITH d AS (DELETE FROM t RETURNING *) SELECT * FROM d",
            "SELECT * FROM t FOR UPDATE",
            "SELECT 1 INTO t2",
            "SHOW search_path",
            "EXPLAIN SELECT 1",
        ] {
            assert!(select(sql).is_err(), "{sql}");
        }
    }

    #[test]
    fn a_trailing_comment_cannot_swallow_the_closing_parenthesis() {
        assert_eq!(
            wrap("SELECT 1 -- note", "SELECT * FROM {q} AS p"),
            "SELECT * FROM (\nSELECT 1 -- note\n) AS p"
        );
    }
}
