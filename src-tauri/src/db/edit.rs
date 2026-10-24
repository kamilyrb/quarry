//! Grid editing (ADR-0026): updates, deletes and inserts on one table, built here from column numbers
//! and text values, never from SQL sent by the frontend. Values are bind parameters cast to the
//! column's type. A batch runs in one transaction; every statement must touch exactly one row, and an
//! update only applies if the edited cells still hold the values that were loaded.

use std::sync::atomic::Ordering;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_postgres::GenericClient;
use tokio_postgres::types::{ToSql, Type};

use super::value::Cell;
use super::{
    PINNED_SEARCH_PATH, READ_ONLY_LOCK_TIMEOUT, READ_ONLY_STATEMENT_TIMEOUT, Session, show,
    verify_settings, with_running,
};
use crate::audit::{AuditEvent, WriteOutcome};
use crate::classifier::StatementKind;
use crate::error::{AppError, AppResult};

/// Key columns must compare exactly from their text form; types whose display may not round-trip
/// (floats, timestamps, bytea previews) cannot identify a row.
const EXACT_TYPES: [Type; 11] = [
    Type::INT2,
    Type::INT4,
    Type::INT8,
    Type::NUMERIC,
    Type::TEXT,
    Type::VARCHAR,
    Type::BPCHAR,
    Type::UUID,
    Type::DATE,
    Type::BOOL,
    Type::NAME,
];

fn exact(type_oid: u32) -> bool {
    EXACT_TYPES.iter().any(|t| t.oid() == type_oid)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditTarget {
    pub oid: u32,
    pub schema: String,
    pub name: String,
    pub primary_key: Vec<i16>,
    pub columns: Vec<TargetColumn>,
    /// Why the table cannot be edited (`not-a-table`, `no-primary-key`, `key-type`), or `None`.
    pub problem: Option<&'static str>,
    #[serde(skip)]
    qualified: String,
    /// Plain tables use `ONLY`, so an inheritance child with the same key is never touched.
    #[serde(skip)]
    plain: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetColumn {
    pub id: i16,
    pub name: String,
    #[serde(rename = "type")]
    pub type_name: String,
    pub not_null: bool,
    pub has_default: bool,
    /// `GENERATED ALWAYS AS IDENTITY`: no value can be written.
    pub identity_always: bool,
    pub generated: bool,
    /// Its loaded value can be compared exactly (keys, and the optimistic check of an update).
    pub exact: bool,
    /// How an update checks that the cell still holds the loaded value: `exact`, `text`, or `None`
    /// (no check is possible for this type; the UI says so).
    pub comparable: Option<&'static str>,
    #[serde(skip)]
    quoted: String,
    #[serde(skip)]
    cast: String,
}

impl TargetColumn {
    fn writable(&self) -> bool {
        !self.generated && !self.identity_always
    }
}

/// One cell: column number and its text input form (`None` = NULL).
#[derive(Debug, Clone, Deserialize)]
pub struct Field {
    pub column: i16,
    pub value: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "op", rename_all = "kebab-case")]
pub enum Edit {
    /// `original`: the loaded values of the changed cells, for the optimistic check.
    Update {
        key: Vec<Field>,
        set: Vec<Field>,
        #[serde(default)]
        original: Vec<Field>,
    },
    Delete {
        key: Vec<Field>,
    },
    /// Columns left out get their default.
    Insert {
        values: Vec<Field>,
    },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditBatch {
    pub table: u32,
    pub edits: Vec<Edit>,
    /// Columns to send back for updated and inserted rows (the result's columns, in order).
    #[serde(default)]
    pub returning: Vec<i16>,
    /// The statements the user reviewed (from `preview_edits`). If the table changed since and the
    /// statements built now differ, nothing runs.
    #[serde(default)]
    pub expected: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyResult {
    /// Per edit: the row as stored now (updates, inserts), `None` for deletes.
    pub rows: Vec<Option<Vec<Value>>>,
    /// What ran, with values written as literals (also what the audit log and history get).
    pub statements: Vec<String>,
}

const TARGET: &str = "\
    SELECT quote_ident(n.nspname) || '.' || quote_ident(c.relname), n.nspname, c.relname, c.relkind::text \
    FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace WHERE c.oid = $1";

/// `cast`: the type values are cast to, without its length limit (an explicit cast to `varchar(3)`
/// truncates silently, while assigning to the column raises "value too long"), schema-qualified by
/// internal name so nothing resolves through the user's search_path. Domains cast to their base
/// type (the column assignment applies the domain's checks); `bit` becomes `varbit`, whose plain
/// form is not limited to one bit. `text`: jsonb, json and enums, whose loaded text compares exactly
/// as text.
const COLUMNS: &str = "\
    SELECT a.attnum, a.attname, quote_ident(a.attname), format_type(a.atttypid, a.atttypmod), b.oid, \
      a.attnotnull, a.atthasdef, a.attidentity::text = 'a', a.attgenerated::text <> '', \
      CASE WHEN b.typcategory = 'A' AND e.oid IS NOT NULL \
        THEN quote_ident(en.nspname) || '.' || quote_ident(CASE WHEN e.oid = 1560 THEN 'varbit' ELSE e.typname END) || '[]' \
        ELSE quote_ident(bn.nspname) || '.' || quote_ident(CASE WHEN b.oid = 1560 THEN 'varbit' ELSE b.typname END) END, \
      b.typtype::text = 'e' OR b.oid IN (114, 3802) \
    FROM pg_attribute a JOIN pg_type t ON t.oid = a.atttypid \
      JOIN pg_type b ON b.oid = CASE WHEN t.typtype = 'd' THEN t.typbasetype ELSE t.oid END \
      JOIN pg_namespace bn ON bn.oid = b.typnamespace \
      LEFT JOIN pg_type e ON e.oid = b.typelem AND b.typcategory = 'A' \
      LEFT JOIN pg_namespace en ON en.oid = e.typnamespace \
    WHERE a.attrelid = $1 AND a.attnum > 0 AND NOT a.attisdropped ORDER BY a.attnum";

const PRIMARY_KEY: &str =
    "SELECT k.conkey FROM pg_constraint k WHERE k.conrelid = $1 AND k.contype = 'p'";

async fn query_target(client: &impl GenericClient, oid: u32) -> AppResult<EditTarget> {
    let head = client.query(TARGET, &[&oid]).await?;
    let columns = client.query(COLUMNS, &[&oid]).await?;
    let key = client.query(PRIMARY_KEY, &[&oid]).await?;
    target_from_rows(oid, &head, &columns, &key)
}

fn target_from_rows(
    oid: u32,
    head: &[tokio_postgres::Row],
    columns: &[tokio_postgres::Row],
    key: &[tokio_postgres::Row],
) -> AppResult<EditTarget> {
    let gone = || AppError::Invalid("the table no longer exists".into());
    let h = head.first().ok_or_else(gone)?;
    let columns: Vec<TargetColumn> = columns
        .iter()
        .filter_map(|r| {
            Some(TargetColumn {
                id: r.try_get(0).ok()?,
                name: r.try_get(1).ok()?,
                quoted: r.try_get(2).ok()?,
                type_name: r.try_get(3).ok()?,
                exact: exact(r.try_get(4).ok()?),
                comparable: if exact(r.try_get(4).ok()?) {
                    Some("exact")
                } else if r.try_get::<_, bool>(10).ok()? {
                    Some("text")
                } else {
                    None
                },
                not_null: r.try_get(5).ok()?,
                has_default: r.try_get(6).ok()?,
                identity_always: r.try_get(7).ok()?,
                generated: r.try_get(8).ok()?,
                cast: r.try_get(9).ok()?,
            })
        })
        .collect();
    let primary_key: Vec<i16> = key
        .first()
        .and_then(|r| r.try_get::<_, Vec<i16>>(0).ok())
        .unwrap_or_default();
    let kind: String = h.try_get(3).map_err(|_| gone())?;
    let problem = if kind != "r" && kind != "p" {
        Some("not-a-table")
    } else if primary_key.is_empty() {
        Some("no-primary-key")
    } else if primary_key
        .iter()
        .any(|k| !columns.iter().any(|c| c.id == *k && c.exact))
    {
        Some("key-type")
    } else {
        None
    };
    Ok(EditTarget {
        oid,
        qualified: h.try_get(0).map_err(|_| gone())?,
        schema: h.try_get(1).map_err(|_| gone())?,
        name: h.try_get(2).map_err(|_| gone())?,
        primary_key,
        columns,
        problem,
        plain: kind == "r",
    })
}

/// A SQL literal for display (preview, audit, history); the statement itself uses parameters.
fn literal(v: &Option<String>) -> String {
    match v {
        None => "NULL".into(),
        Some(s) => format!("'{}'", s.replace('\'', "''")),
    }
}

/// One statement in two forms: with `$n` parameters (run) and with literals (shown, audited).
#[derive(Debug, PartialEq)]
pub(crate) struct Built {
    pub sql: String,
    pub display: String,
    pub params: Vec<Option<String>>,
}

struct Builder<'a> {
    target: &'a EditTarget,
    sql: String,
    display: String,
    params: Vec<Option<String>>,
}

impl<'a> Builder<'a> {
    fn new(target: &'a EditTarget) -> Self {
        Builder {
            target,
            sql: String::new(),
            display: String::new(),
            params: vec![],
        }
    }
    fn push(&mut self, s: &str) {
        self.sql.push_str(s);
        self.display.push_str(s);
    }
    /// A parameter cast to the column's type: (SQL, display). Used once or twice in a statement.
    fn expr(&mut self, column: &TargetColumn, v: &Option<String>) -> (String, String) {
        self.params.push(v.clone());
        (
            format!(
                "CAST(CAST(${} AS pg_catalog.text) AS {})",
                self.params.len(),
                column.cast
            ),
            format!("{}::{}", literal(v), column.cast),
        )
    }
    fn push2(&mut self, sql: &str, display: &str) {
        self.sql.push_str(sql);
        self.display.push_str(display);
    }
    fn value(&mut self, column: &TargetColumn, v: &Option<String>) {
        let (sql, display) = self.expr(column, v);
        self.push2(&sql, &display);
    }
    /// `col = v`, or for an optimistic check also NULL = NULL; operators pinned to pg_catalog.
    fn equals(&mut self, column: &TargetColumn, v: &Option<String>, null_safe: bool) {
        let q = column.quoted.clone();
        let (lhs, (sql, display)) = match column.comparable {
            Some("text") => {
                self.params.push(v.clone());
                let n = self.params.len();
                (
                    format!("CAST({q} AS pg_catalog.text)"),
                    (format!("CAST(${n} AS pg_catalog.text)"), literal(v)),
                )
            }
            _ => (q.clone(), self.expr(column, v)),
        };
        let eq = |rhs: &str| {
            if null_safe {
                format!("({lhs} OPERATOR(pg_catalog.=) {rhs} OR ({q} IS NULL AND {rhs} IS NULL))")
            } else {
                format!("{lhs} OPERATOR(pg_catalog.=) {rhs}")
            }
        };
        self.push2(&eq(&sql), &eq(&display));
    }
    fn column(&self, id: i16) -> AppResult<&'a TargetColumn> {
        self.target
            .columns
            .iter()
            .find(|c| c.id == id)
            .ok_or_else(|| AppError::Invalid(format!("column {id} is not in the table")))
    }
    /// `WHERE k1 = v1 AND …`; the key must be exactly the primary key, without NULLs.
    fn key(&mut self, key: &[Field]) -> AppResult<()> {
        let mut ids: Vec<i16> = key.iter().map(|f| f.column).collect();
        ids.sort();
        let mut pk = self.target.primary_key.clone();
        pk.sort();
        if ids != pk || key.iter().any(|f| f.value.is_none()) {
            return Err(AppError::Invalid(
                "a row must be identified by its full primary key".into(),
            ));
        }
        self.push(" WHERE ");
        for (i, f) in key.iter().enumerate() {
            let c = self.column(f.column)?;
            if i > 0 {
                self.push(" AND ");
            }
            self.equals(c, &f.value, false);
        }
        Ok(())
    }
    fn returning(&mut self, returning: &[i16]) -> AppResult<()> {
        let cols = returning
            .iter()
            .map(|id| self.column(*id).map(|c| c.quoted.clone()))
            .collect::<AppResult<Vec<_>>>()?;
        self.push(&format!(
            " RETURNING {}",
            if cols.is_empty() {
                "true".into()
            } else {
                cols.join(", ")
            }
        ));
        Ok(())
    }
    fn done(self) -> Built {
        Built {
            sql: self.sql,
            display: self.display,
            params: self.params,
        }
    }
}

pub(crate) fn build(target: &EditTarget, edit: &Edit, returning: &[i16]) -> AppResult<Built> {
    if let Some(problem) = target.problem {
        return Err(AppError::Invalid(format!(
            "this table cannot be edited ({problem})"
        )));
    }
    let mut b = Builder::new(target);
    let q = &target.qualified;
    let only = if target.plain { "ONLY " } else { "" };
    match edit {
        Edit::Update { key, set, original } => {
            if set.is_empty() {
                return Err(AppError::Invalid("an update needs a changed cell".into()));
            }
            b.push(&format!("UPDATE {only}{q} SET "));
            for (i, f) in set.iter().enumerate() {
                let c = b.column(f.column)?;
                if !c.writable() {
                    return Err(AppError::Invalid(format!("{} cannot be written", c.name)));
                }
                if i > 0 {
                    b.push(", ");
                }
                b.push(&format!("{} = ", c.quoted));
                b.value(c, &f.value);
            }
            b.key(key)?;
            // Optimistic check: every changed cell whose type compares exactly must still hold the
            // loaded value. Required, not optional: a missing original fails closed.
            for f in set {
                let c = b.column(f.column)?;
                if c.comparable.is_none() {
                    continue;
                }
                let loaded = original
                    .iter()
                    .find(|o| o.column == f.column)
                    .ok_or_else(|| {
                        AppError::Invalid(format!("the loaded value of {} is missing", c.name))
                    })?;
                b.push(" AND ");
                b.equals(c, &loaded.value, true);
            }
            b.returning(returning)?;
        }
        Edit::Delete { key } => {
            b.push(&format!("DELETE FROM {only}{q}"));
            b.key(key)?;
            b.returning(&[])?;
        }
        Edit::Insert { values } => {
            if values.is_empty() {
                b.push(&format!("INSERT INTO {q} DEFAULT VALUES"));
            } else {
                let cols = values
                    .iter()
                    .map(|f| {
                        let c = b.column(f.column)?;
                        if !c.writable() {
                            return Err(AppError::Invalid(format!("{} cannot be written", c.name)));
                        }
                        Ok(c.quoted.clone())
                    })
                    .collect::<AppResult<Vec<_>>>()?;
                b.push(&format!("INSERT INTO {q} ({}) VALUES (", cols.join(", ")));
                for (i, f) in values.iter().enumerate() {
                    if i > 0 {
                        b.push(", ");
                    }
                    let c = b.column(f.column)?;
                    b.value(c, &f.value);
                }
                b.push(")");
            }
            b.returning(returning)?;
        }
    }
    Ok(b.done())
}

impl Session {
    /// Table facts the grid needs to decide whether a result can be edited (read-only catalog queries).
    pub async fn edit_target(&self, table: u32) -> AppResult<EditTarget> {
        let mut r = self
            .catalog_queries(&[TARGET, COLUMNS, PRIMARY_KEY], &[&table])
            .await?
            .into_iter();
        let (head, columns, key) = (
            r.next().unwrap_or_default(),
            r.next().unwrap_or_default(),
            r.next().unwrap_or_default(),
        );
        target_from_rows(table, &head, &columns, &key)
    }

    /// The statements a batch would run, with literals, without running them.
    pub async fn preview_edits(&self, batch: &EditBatch) -> AppResult<Vec<String>> {
        let target = self.edit_target(batch.table).await?;
        batch
            .edits
            .iter()
            .map(|e| build(&target, e, &batch.returning).map(|b| b.display))
            .collect()
    }

    /// Applies a batch in one transaction. Read-write sessions: not inside a transaction the user
    /// opened. Production: only while unlocked, with the database name, every statement audited first
    /// (fail closed), and a fresh session afterwards, like any unlocked write (ADR-0016).
    pub async fn apply_edits(
        &self,
        batch: &EditBatch,
        confirmation: Option<&str>,
        audit: &(dyn Fn(AuditEvent) -> AppResult<()> + Sync),
    ) -> AppResult<ApplyResult> {
        if batch.edits.is_empty() {
            return Err(AppError::EmptyQuery);
        }
        let unlocked_write = match self.mode {
            super::Mode::ReadWrite => false,
            super::Mode::ReadOnly if self.prod && self.is_unlocked() => {
                if confirmation != Some(self.database.as_str()) {
                    return Err(AppError::ConfirmationRequired(
                        "type the database name to apply changes on production".into(),
                    ));
                }
                true
            }
            super::Mode::ReadOnly => {
                return Err(AppError::ReadOnly(
                    crate::classifier::ReadOnlyViolation::NotRead {
                        kind: StatementKind::Write,
                        start: 0,
                        end: 0,
                    },
                ));
            }
        };
        let epoch = self.cancel_epoch.load(Ordering::SeqCst);
        let mut guard = self.client.lock().await;
        if self.closed.load(Ordering::SeqCst) {
            *guard = None;
        }
        let client = guard.as_mut().ok_or(AppError::NotConnected)?;
        if self.cancel_epoch.load(Ordering::SeqCst) != epoch {
            return Err(AppError::Cancelled);
        }
        if unlocked_write && !self.is_unlocked() {
            return Err(AppError::ConfirmationRequired(
                "writes are locked again; unlock to apply changes".into(),
            ));
        }
        if !unlocked_write && super::estimate::in_user_transaction(client).await {
            return Err(AppError::Invalid(
                "a transaction is open in this session; commit or roll it back first".into(),
            ));
        }
        let flags = self.flags(epoch);
        // A result entry only follows a write entry: refusals before any write is audited stay out.
        let wrote = std::sync::atomic::AtomicBool::new(false);
        let result = async {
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
            // Names and types come from the catalog inside this transaction, never from the caller.
            let target = query_target(&tx, batch.table).await?;
            let built = batch
                .edits
                .iter()
                .map(|e| build(&target, e, &batch.returning))
                .collect::<AppResult<Vec<_>>>()?;
            if let Some(expected) = &batch.expected
                && built.iter().map(|b| &b.display).ne(expected.iter())
            {
                return Err(AppError::Invalid(
                    "the table changed since the changes were reviewed; review them again".into(),
                ));
            }
            if unlocked_write {
                for b in &built {
                    wrote.store(true, Ordering::SeqCst);
                    audit(AuditEvent::write(&b.display, StatementKind::Write, false))?;
                }
            }
            // Triggers run with the user's own path, as for any statement they type.
            tx.execute(
                "SELECT pg_catalog.set_config('search_path', $1, true)",
                &[&user_path],
            )
            .await?;
            let rows = with_running(&flags, async {
                let mut out = Vec::with_capacity(built.len());
                for (i, (b, edit)) in built.iter().zip(&batch.edits).enumerate() {
                    let params: Vec<&(dyn ToSql + Sync)> =
                        b.params.iter().map(|p| p as &(dyn ToSql + Sync)).collect();
                    let returned = tx.query(b.sql.as_str(), &params).await?;
                    if returned.len() != 1 {
                        return Err(AppError::Invalid(format!(
                            "change {} matched {} rows instead of 1 (the row was changed or deleted since it \
                             was loaded); nothing was applied",
                            i + 1,
                            returned.len()
                        )));
                    }
                    out.push(match edit {
                        Edit::Delete { .. } => None,
                        _ => Some(
                            (0..returned[0].len())
                                .map(|c| returned[0].try_get::<_, Cell>(c).map(|Cell(v)| v))
                                .collect::<Result<Vec<_>, _>>()?,
                        ),
                    });
                }
                Ok(out)
            })
            .await?;
            tx.commit().await.map_err(|e| match e.as_db_error() {
                Some(_) => AppError::from(e),
                None => AppError::CommitUnknown(e.to_string()),
            })?;
            Ok::<_, AppError>(ApplyResult {
                rows,
                statements: built.into_iter().map(|b| b.display).collect(),
            })
        }
        .await;
        if unlocked_write {
            let outcome = match &result {
                Ok(r) => AuditEvent::WriteResult {
                    outcome: WriteOutcome::Committed,
                    rows_affected: Some(r.rows.len() as u64),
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
            if wrote.load(Ordering::SeqCst)
                && let Err(e) = audit(outcome)
            {
                eprintln!("socviewer: could not record the outcome of a production edit: {e}");
            }
            // Same as an unlocked write: nothing the transaction did may outlive it in the session.
            *guard = None;
            match self.reopen().await {
                Ok(fresh) => *guard = Some(fresh),
                Err(e) => eprintln!("socviewer: could not reopen the session after an edit: {e}"),
            }
        } else if result.is_err() && client.batch_execute("ROLLBACK").await.is_err() {
            *guard = None;
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn col(id: i16, name: &str, cast: &str, comparable: Option<&'static str>) -> TargetColumn {
        TargetColumn {
            id,
            name: name.into(),
            quoted: name.into(),
            type_name: cast.into(),
            cast: cast.into(),
            not_null: false,
            has_default: false,
            identity_always: false,
            generated: false,
            exact: comparable == Some("exact"),
            comparable,
        }
    }

    fn target() -> EditTarget {
        EditTarget {
            oid: 1,
            schema: "public".into(),
            name: "orders".into(),
            qualified: "public.orders".into(),
            plain: true,
            primary_key: vec![1],
            columns: vec![
                col(1, "id", "pg_catalog.int8", Some("exact")),
                col(2, "note", "pg_catalog.varchar", Some("exact")),
                col(3, "at", "pg_catalog.timestamptz", None),
                TargetColumn {
                    generated: true,
                    ..col(4, "total2", "pg_catalog.numeric", Some("exact"))
                },
                col(5, "doc", "pg_catalog.jsonb", Some("text")),
            ],
            problem: None,
        }
    }

    fn f(column: i16, value: Option<&str>) -> Field {
        Field {
            column,
            value: value.map(str::to_string),
        }
    }

    #[test]
    fn update_uses_parameters_pinned_operators_and_checks_loaded_values() {
        let b = build(
            &target(),
            &Edit::Update {
                key: vec![f(1, Some("7"))],
                set: vec![f(2, Some("it's")), f(3, None), f(5, Some("{}"))],
                original: vec![f(2, Some("old")), f(5, Some("{\"a\": 1}"))],
            },
            &[1, 2],
        )
        .unwrap();
        assert_eq!(
            b.sql,
            "UPDATE ONLY public.orders SET note = CAST(CAST($1 AS pg_catalog.text) AS pg_catalog.varchar), \
             at = CAST(CAST($2 AS pg_catalog.text) AS pg_catalog.timestamptz), \
             doc = CAST(CAST($3 AS pg_catalog.text) AS pg_catalog.jsonb) \
             WHERE id OPERATOR(pg_catalog.=) CAST(CAST($4 AS pg_catalog.text) AS pg_catalog.int8) \
             AND (note OPERATOR(pg_catalog.=) CAST(CAST($5 AS pg_catalog.text) AS pg_catalog.varchar) OR \
             (note IS NULL AND CAST(CAST($5 AS pg_catalog.text) AS pg_catalog.varchar) IS NULL)) \
             AND (CAST(doc AS pg_catalog.text) OPERATOR(pg_catalog.=) CAST($6 AS pg_catalog.text) OR \
             (doc IS NULL AND CAST($6 AS pg_catalog.text) IS NULL)) RETURNING id, note"
        );
        assert_eq!(
            b.params,
            [
                Some("it's".into()),
                None,
                Some("{}".into()),
                Some("7".into()),
                Some("old".into()),
                Some("{\"a\": 1}".into())
            ]
        );
        assert!(
            b.display.contains("note = 'it''s'::pg_catalog.varchar"),
            "{}",
            b.display
        );
    }

    #[test]
    fn a_missing_loaded_value_fails_closed() {
        let missing = Edit::Update {
            key: vec![f(1, Some("7"))],
            set: vec![f(2, Some("x"))],
            original: vec![],
        };
        assert!(build(&target(), &missing, &[]).is_err());
        // Types without a comparison need none (the UI says there is no conflict check).
        let ts = Edit::Update {
            key: vec![f(1, Some("7"))],
            set: vec![f(3, Some("2026-01-01"))],
            original: vec![],
        };
        assert!(build(&target(), &ts, &[]).is_ok());
    }

    #[test]
    fn delete_and_insert() {
        let t = target();
        let d = build(
            &t,
            &Edit::Delete {
                key: vec![f(1, Some("7"))],
            },
            &[1],
        )
        .unwrap();
        assert_eq!(
            d.sql,
            "DELETE FROM ONLY public.orders WHERE id OPERATOR(pg_catalog.=) \
             CAST(CAST($1 AS pg_catalog.text) AS pg_catalog.int8) RETURNING true"
        );
        let i = build(
            &t,
            &Edit::Insert {
                values: vec![f(2, Some("x"))],
            },
            &[1, 2],
        )
        .unwrap();
        assert_eq!(
            i.sql,
            "INSERT INTO public.orders (note) VALUES (CAST(CAST($1 AS pg_catalog.text) AS pg_catalog.varchar)) RETURNING id, note"
        );
        let empty = build(&t, &Edit::Insert { values: vec![] }, &[]).unwrap();
        assert_eq!(
            empty.sql,
            "INSERT INTO public.orders DEFAULT VALUES RETURNING true"
        );
        let partitioned = EditTarget { plain: false, ..t };
        let d = build(
            &partitioned,
            &Edit::Delete {
                key: vec![f(1, Some("7"))],
            },
            &[],
        )
        .unwrap();
        assert!(
            d.sql.starts_with("DELETE FROM public.orders WHERE"),
            "{}",
            d.sql
        );
    }

    #[test]
    fn refuses_what_it_cannot_do_safely() {
        let t = target();
        assert!(build(&t, &Edit::Delete { key: vec![] }, &[]).is_err());
        assert!(
            build(
                &t,
                &Edit::Delete {
                    key: vec![f(1, None)]
                },
                &[]
            )
            .is_err()
        );
        assert!(
            build(
                &t,
                &Edit::Delete {
                    key: vec![f(2, Some("x"))]
                },
                &[]
            )
            .is_err()
        );
        let upd = |set| Edit::Update {
            key: vec![f(1, Some("1"))],
            set,
            original: vec![],
        };
        assert!(build(&t, &upd(vec![f(9, Some("x"))]), &[]).is_err());
        assert!(build(&t, &upd(vec![f(4, Some("1"))]), &[]).is_err());
        assert!(build(&t, &upd(vec![]), &[]).is_err());
        let view = EditTarget {
            problem: Some("not-a-table"),
            ..t
        };
        assert!(
            build(
                &view,
                &Edit::Delete {
                    key: vec![f(1, Some("1"))]
                },
                &[]
            )
            .is_err()
        );
    }
}
