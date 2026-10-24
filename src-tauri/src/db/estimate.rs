//! Planner estimate of the rows a write would touch, for the confirmation dialog (ADR-0024).
//!
//! `EXPLAIN (FORMAT JSON)` without `ANALYZE`: the statement is planned, never executed. It runs on
//! the user's own session (so names resolve with their `search_path`), in its own `READ ONLY`
//! transaction with short timeouts, always rolled back. Never inside a transaction the user opened:
//! our `ROLLBACK` would end theirs.

use std::sync::atomic::Ordering;

use pg_query::NodeEnum;
use serde::Serialize;
use serde_json::Value;

use super::value::Cell;
use super::{PINNED_SEARCH_PATH, Session, show, verify_settings};
use crate::classifier::{self, StatementKind};
use crate::error::{AppError, AppResult};

/// Planning can wait for a lock (`UPDATE` takes `ROW EXCLUSIVE` while planning); give up quickly.
const ESTIMATE_STATEMENT_TIMEOUT: &str = "5s";
const ESTIMATE_LOCK_TIMEOUT: &str = "1s";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Estimate {
    /// Planner estimate; `None` with a `reason` when there is none.
    pub rows: Option<f64>,
    /// `not-a-dml` (nothing to estimate), `open-transaction`, `unavailable` (the planner could not
    /// answer: lock or statement timeout, an error in the statement).
    pub reason: Option<&'static str>,
    /// The server's message for `unavailable`.
    pub detail: Option<String>,
}

impl Estimate {
    fn none(reason: &'static str, detail: Option<String>) -> Self {
        Estimate {
            rows: None,
            reason: Some(reason),
            detail,
        }
    }
}

/// Only these can be planned without running anything; `SELECT` only when it holds a writable CTE.
fn explainable(text: &str) -> bool {
    let Ok(parsed) = pg_query::parse(text) else {
        return false;
    };
    let [stmt] = parsed.protobuf.stmts.as_slice() else {
        return false;
    };
    matches!(
        stmt.stmt.as_ref().and_then(|s| s.node.as_ref()),
        Some(
            NodeEnum::InsertStmt(_)
                | NodeEnum::UpdateStmt(_)
                | NodeEnum::DeleteStmt(_)
                | NodeEnum::MergeStmt(_)
                | NodeEnum::SelectStmt(_)
        )
    )
}

/// Rows of the first `ModifyTable` node's outer input: the rows it would change. Its other children
/// (InitPlans for subqueries, CTEs) come first in `Plans` and must not be taken for it; `ModifyTable`
/// itself reports 0 rows without `RETURNING`. No ModifyTable or no outer child: no estimate.
pub fn rows_from_plan(explain: &Value) -> Option<f64> {
    fn find(plan: &Value) -> Option<Option<f64>> {
        if plan["Node Type"] == "ModifyTable" {
            return Some(
                plan["Plans"]
                    .as_array()
                    .and_then(|ps| ps.iter().find(|p| p["Parent Relationship"] == "Outer"))
                    .and_then(|p| p["Plan Rows"].as_f64()),
            );
        }
        plan["Plans"].as_array()?.iter().find_map(find)
    }
    find(&explain.get(0)?["Plan"]).flatten()
}

/// Whether the session is inside a transaction block the user opened (or in an unknown state), where
/// our own BEGIN / ROLLBACK must not run. During the first command of a transaction `now()` and
/// `statement_timestamp()` are equal; inside an open block they differ; an aborted transaction fails
/// the query. One simple-protocol message: with the extended protocol the statement timestamp moves
/// between Parse and Execute. Read-only sessions never keep a transaction open.
pub(super) async fn in_user_transaction(client: &tokio_postgres::Client) -> bool {
    let outside = client
        .simple_query(
            "SELECT pg_catalog.now() OPERATOR(pg_catalog.=) pg_catalog.statement_timestamp()",
        )
        .await
        .ok()
        .and_then(|msgs| {
            msgs.into_iter().find_map(|m| match m {
                tokio_postgres::SimpleQueryMessage::Row(r) => r.get(0).map(|v| v == "t"),
                _ => None,
            })
        });
    outside != Some(true)
}

impl Session {
    pub async fn estimate_rows(&self, sql: &str) -> AppResult<Estimate> {
        let statements = classifier::classify(sql)
            .map_err(|classifier::ClassifyError::Parse(m)| AppError::Parse(m))?;
        let statement = match statements.as_slice() {
            [] => return Err(AppError::EmptyQuery),
            [one] => one.clone(),
            _ => return Err(AppError::MultipleStatements),
        };
        let text = statement.text(sql).to_owned();
        if statement.kind != StatementKind::Write || statement.copy_stdio || !explainable(&text) {
            return Ok(Estimate::none("not-a-dml", None));
        }
        let mut guard = self.client.lock().await;
        if self.closed.load(Ordering::SeqCst) {
            *guard = None;
        }
        let client = guard.as_mut().ok_or(AppError::NotConnected)?;
        if in_user_transaction(client).await {
            return Ok(Estimate::none("open-transaction", None));
        }
        let result = async {
            let tx = client.build_transaction().read_only(true).start().await?;
            tx.batch_execute(&format!(
                "SET LOCAL standard_conforming_strings = on; \
                 SET LOCAL statement_timeout = '{ESTIMATE_STATEMENT_TIMEOUT}'; \
                 SET LOCAL lock_timeout = '{ESTIMATE_LOCK_TIMEOUT}'"
            ))
            .await?;
            let user_path = show(&tx, "SHOW search_path").await?;
            tx.batch_execute(PINNED_SEARCH_PATH).await?;
            verify_settings(&tx, true).await?;
            tx.execute(
                "SELECT pg_catalog.set_config('search_path', $1, true)",
                &[&user_path],
            )
            .await?;
            // Planned only: no ANALYZE, so nothing in the statement runs.
            let rows = tx
                .query(format!("EXPLAIN (FORMAT JSON) {text}").as_str(), &[])
                .await;
            tx.rollback().await?;
            Ok::<_, AppError>(rows)
        }
        .await;
        match result {
            Ok(Ok(rows)) => {
                // Mislabelled IMMUTABLE / STABLE user code can run while planning; an advisory lock it
                // took survives the rollback. Same check as after every read (ADR-0011).
                match super::advisory_lock_check(client).await {
                    Ok(None) => {}
                    Ok(Some(released)) => return Err(released),
                    Err(e) => {
                        *guard = None;
                        return Err(e);
                    }
                }
                let plan = rows
                    .first()
                    .and_then(|r| r.try_get::<_, Cell>(0).ok())
                    .and_then(|Cell(v)| v.as_str().and_then(|s| serde_json::from_str(s).ok()));
                Ok(match plan.as_ref().and_then(rows_from_plan) {
                    Some(n) => Estimate {
                        rows: Some(n),
                        reason: None,
                        detail: None,
                    },
                    None => Estimate::none("unavailable", None),
                })
            }
            // The planner refused (lock or statement timeout, a mistake in the statement): no estimate.
            Ok(Err(e)) => Ok(Estimate::none(
                "unavailable",
                Some(AppError::from(e).to_string()),
            )),
            Err(e) => {
                // Unknown transaction state: get back to a clean one or drop the connection.
                if client.batch_execute("ROLLBACK").await.is_err() {
                    *guard = None;
                }
                Err(e)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn rows_come_from_the_outer_input_of_modify_table() {
        let update = json!([{ "Plan": { "Node Type": "ModifyTable", "Plan Rows": 0,
            "Plans": [{ "Node Type": "Seq Scan", "Parent Relationship": "Outer", "Plan Rows": 1234 }] } }]);
        assert_eq!(rows_from_plan(&update), Some(1234.0));
        // A subquery's InitPlan comes first: it is not the rows being changed (db-safety-reviewer).
        let init_plan = json!([{ "Plan": { "Node Type": "ModifyTable", "Plan Rows": 0, "Plans": [
            { "Node Type": "Result", "Parent Relationship": "InitPlan", "Plan Rows": 1 },
            { "Node Type": "Seq Scan", "Parent Relationship": "Outer", "Plan Rows": 33333 }] } }]);
        assert_eq!(rows_from_plan(&init_plan), Some(33333.0));
        // A writable CTE: the ModifyTable sits below the top node.
        let cte = json!([{ "Plan": { "Node Type": "Result", "Plan Rows": 1,
            "Plans": [{ "Node Type": "ModifyTable", "Plan Rows": 0, "Parent Relationship": "Member",
                "Plans": [{ "Node Type": "Index Scan", "Parent Relationship": "Outer", "Plan Rows": 7 }] }] } }]);
        assert_eq!(rows_from_plan(&cte), Some(7.0));
        // No outer input, or no ModifyTable: no number rather than a wrong one.
        let odd = json!([{ "Plan": { "Node Type": "ModifyTable", "Plan Rows": 0, "Plans": [] } }]);
        assert_eq!(rows_from_plan(&odd), None);
        assert_eq!(
            rows_from_plan(&json!([{ "Plan": { "Node Type": "Result", "Plan Rows": 1 } }])),
            None
        );
        assert_eq!(rows_from_plan(&json!([])), None);
    }

    #[test]
    fn only_dml_is_explained() {
        for sql in [
            "UPDATE t SET a = 1",
            "DELETE FROM t",
            "INSERT INTO t SELECT 1",
            "WITH d AS (DELETE FROM t RETURNING *) SELECT count(*) FROM d",
        ] {
            assert!(explainable(sql), "{sql}");
        }
        for sql in [
            "TRUNCATE t",
            "DO $$ BEGIN END $$",
            "CALL p()",
            "VACUUM t",
            "COPY t FROM '/x'",
            "SELEC",
        ] {
            assert!(!explainable(sql), "{sql}");
        }
    }
}
