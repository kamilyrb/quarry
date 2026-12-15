//! SQL statement classifier: layer 2 of the read-only defense (ADR-0004, ADR-0010).
//!
//! Every statement is parsed with the real PostgreSQL parser (`pg_query`) and put into one class.
//! Only [`StatementKind::Read`] may run on a read-only connection. The rules fail closed:
//! input that does not parse is rejected, and any statement type not explicitly recognised as a
//! read is treated as DDL.

use pg_query::NodeEnum;
use pg_query::protobuf::RawStmt;
use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum StatementKind {
    Read,
    Write,
    Ddl,
    TxControl,
    Session,
}

/// Extra warnings shown in every environment, not only prod (ADR-0004 §2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Risk {
    UpdateWithoutWhere,
    DeleteWithoutWhere,
    Drop,
    Truncate,
    /// Calls a built-in function with side effects (e.g. `nextval`, `set_config`, `pg_terminate_backend`).
    SideEffectFunction,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Statement {
    pub kind: StatementKind,
    pub risks: Vec<Risk>,
    /// Byte range of the statement in the original input, without the trailing `;`.
    pub start: usize,
    pub end: usize,
    /// Unqualified names of every function and operator the statement calls directly, so the
    /// executor can check their volatility in `pg_catalog` (ADR-0011). Not sent to the frontend.
    #[serde(skip)]
    pub functions: Vec<String>,
    #[serde(skip)]
    pub operators: Vec<String>,
    /// Unqualified names of the tables and views the statement names.
    #[serde(skip)]
    pub relations: Vec<String>,
    /// Type names the statement casts to (user casts and domain checks can run functions).
    #[serde(skip)]
    pub types: Vec<String>,
    /// `COPY … FROM STDIN` / `TO STDOUT`: needs the COPY sub-protocol, which the executor does not speak.
    #[serde(skip)]
    pub copy_stdio: bool,
    /// May carry a secret in a literal (role passwords, user mappings, servers, subscriptions); the
    /// audit log stores it normalized (ADR-0016).
    #[serde(skip)]
    pub sensitive: bool,
}

impl Statement {
    pub fn text<'a>(&self, sql: &'a str) -> &'a str {
        &sql[self.start..self.end]
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ClassifyError {
    #[error("{0}")]
    Parse(String),
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ReadOnlyViolation {
    #[error("statement could not be parsed: {0}")]
    Unparsable(String),
    #[error("{kind:?} statement is not allowed on a read-only connection")]
    NotRead {
        kind: StatementKind,
        start: usize,
        end: usize,
    },
}

/// Splits `sql` into statements and classifies each one.
pub fn classify(sql: &str) -> Result<Vec<Statement>, ClassifyError> {
    let parsed = pg_query::parse(sql).map_err(|e| ClassifyError::Parse(e.to_string()))?;
    parsed
        .protobuf
        .stmts
        .iter()
        .map(|raw| classify_raw(sql, raw))
        .collect()
}

/// Layer 2 gate: returns the statements only if every one of them is a read.
pub fn check_read_only(sql: &str) -> Result<Vec<Statement>, ReadOnlyViolation> {
    let stmts =
        classify(sql).map_err(|ClassifyError::Parse(m)| ReadOnlyViolation::Unparsable(m))?;
    if let Some(bad) = stmts.iter().find(|s| s.kind != StatementKind::Read) {
        return Err(ReadOnlyViolation::NotRead {
            kind: bad.kind,
            start: bad.start,
            end: bad.end,
        });
    }
    Ok(stmts)
}

fn classify_raw(sql: &str, raw: &RawStmt) -> Result<Statement, ClassifyError> {
    let node = raw
        .stmt
        .as_ref()
        .and_then(|n| n.node.as_ref())
        .ok_or_else(|| ClassifyError::Parse("empty statement node".into()))?;
    let (start, end) = span(sql, raw)?;

    let mut risks = Vec::new();
    let mut kind = top_level_kind(node, &mut risks);

    // Nested checks over the whole tree, so nothing hides inside a CTE, subquery or EXPLAIN.
    let tree = serde_json::to_value(node).map_err(|e| ClassifyError::Parse(e.to_string()))?;
    let mut found = Nested::default();
    walk(&tree, &mut found);
    if found.side_effect_function {
        risks.push(Risk::SideEffectFunction);
    }
    if kind == StatementKind::Read
        && !matches!(node, NodeEnum::ExplainStmt(e) if !explain_executes(e))
    {
        if found.into_clause {
            kind = StatementKind::Ddl;
        } else if found.dml || found.locking || found.side_effect_function {
            kind = StatementKind::Write;
        }
    }

    for list in [&mut found.functions, &mut found.operators, &mut found.types] {
        list.sort();
        list.dedup();
    }
    let secret_function = found
        .functions
        .iter()
        .any(|f| SECRET_FUNCTIONS.contains(&f.as_str()));
    Ok(Statement {
        kind,
        risks,
        start,
        end,
        functions: found.functions,
        operators: found.operators,
        relations: found.relations,
        types: found.types,
        copy_stdio: matches!(node, NodeEnum::CopyStmt(c) if !c.is_program && c.filename.is_empty()),
        sensitive: secret_function
            || matches!(
                node,
                NodeEnum::CreateRoleStmt(_)
                | NodeEnum::AlterRoleStmt(_)
                // Settings can hold API keys and connection strings.
                | NodeEnum::AlterRoleSetStmt(_)
                | NodeEnum::AlterDatabaseSetStmt(_)
                | NodeEnum::AlterSystemStmt(_)
                | NodeEnum::VariableSetStmt(_)
                | NodeEnum::CreateUserMappingStmt(_)
                | NodeEnum::AlterUserMappingStmt(_)
                | NodeEnum::CreateForeignServerStmt(_)
                | NodeEnum::AlterForeignServerStmt(_)
                | NodeEnum::CreateSubscriptionStmt(_)
                | NodeEnum::AlterSubscriptionStmt(_)
            ),
    })
}

fn top_level_kind(node: &NodeEnum, risks: &mut Vec<Risk>) -> StatementKind {
    use StatementKind::*;
    match node {
        // The only statement types that can ever be a read. Nested checks may still upgrade them.
        NodeEnum::SelectStmt(_) | NodeEnum::VariableShowStmt(_) => Read,
        NodeEnum::ExplainStmt(e) => match e.query.as_ref().and_then(|q| q.node.as_ref()) {
            Some(inner) if explain_executes(e) => top_level_kind(inner, risks),
            Some(_) => Read,
            None => Ddl,
        },
        // COPY TO STDOUT is a read; COPY FROM, or writing to a server file or program, is not.
        NodeEnum::CopyStmt(c) if c.is_from || c.is_program || !c.filename.is_empty() => Write,
        NodeEnum::CopyStmt(_) => Read,

        NodeEnum::InsertStmt(_) | NodeEnum::MergeStmt(_) => Write,
        NodeEnum::UpdateStmt(u) => {
            if u.where_clause.is_none() {
                risks.push(Risk::UpdateWithoutWhere);
            }
            Write
        }
        NodeEnum::DeleteStmt(d) => {
            if d.where_clause.is_none() {
                risks.push(Risk::DeleteWithoutWhere);
            }
            Write
        }
        NodeEnum::TruncateStmt(_) => {
            risks.push(Risk::Truncate);
            Write
        }
        // DO / CALL / EXECUTE run code we cannot see; LOCK and NOTIFY have side effects.
        NodeEnum::DoStmt(_)
        | NodeEnum::CallStmt(_)
        | NodeEnum::ExecuteStmt(_)
        | NodeEnum::LockStmt(_)
        | NodeEnum::NotifyStmt(_) => Write,

        NodeEnum::TransactionStmt(_) => TxControl,
        NodeEnum::VariableSetStmt(_)
        | NodeEnum::DiscardStmt(_)
        | NodeEnum::ListenStmt(_)
        | NodeEnum::UnlistenStmt(_)
        | NodeEnum::PrepareStmt(_)
        | NodeEnum::DeallocateStmt(_)
        | NodeEnum::DeclareCursorStmt(_)
        | NodeEnum::FetchStmt(_)
        | NodeEnum::ClosePortalStmt(_)
        | NodeEnum::LoadStmt(_) => Session,

        NodeEnum::DropStmt(_) | NodeEnum::DropdbStmt(_) | NodeEnum::DropRoleStmt(_) => {
            risks.push(Risk::Drop);
            Ddl
        }
        // Fail closed: everything else (CREATE, ALTER, GRANT, VACUUM, ... and future node types).
        _ => Ddl,
    }
}

/// `EXPLAIN` alone only plans the query; `EXPLAIN ANALYZE` executes it.
fn explain_executes(e: &pg_query::protobuf::ExplainStmt) -> bool {
    e.options.iter().any(|opt| {
        let Some(NodeEnum::DefElem(d)) = opt.node.as_ref() else {
            return true; // unknown option shape: assume it executes
        };
        if !d.defname.eq_ignore_ascii_case("analyze") {
            return false;
        }
        match d.arg.as_ref().and_then(|a| a.node.as_ref()) {
            None => true,
            Some(NodeEnum::String(s)) => !matches!(
                s.sval.to_ascii_lowercase().as_str(),
                "false" | "off" | "no" | "0"
            ),
            Some(NodeEnum::Boolean(b)) => b.boolval,
            Some(NodeEnum::Integer(i)) => i.ival != 0,
            Some(_) => true,
        }
    })
}

#[derive(Default)]
struct Nested {
    dml: bool,
    locking: bool,
    into_clause: bool,
    side_effect_function: bool,
    functions: Vec<String>,
    operators: Vec<String>,
    relations: Vec<String>,
    types: Vec<String>,
}

/// Walks the serialized parse tree. Using the generic JSON form means every node type is visited,
/// including ones `pg_query`'s own iterator skips.
fn walk(v: &Value, found: &mut Nested) {
    match v {
        Value::Object(map) => {
            for (key, child) in map {
                match key.as_str() {
                    "InsertStmt" | "UpdateStmt" | "DeleteStmt" | "MergeStmt" => found.dml = true,
                    "LockingClause" => found.locking = true,
                    "into_clause" if !child.is_null() => found.into_clause = true,
                    "FuncCall" => {
                        match last_name(&child["funcname"]) {
                            Some(name) => found.functions.push(name.to_owned()),
                            None => found.side_effect_function = true,
                        }
                        if is_side_effect_call(child) {
                            found.side_effect_function = true;
                        }
                    }
                    "AExpr" => match last_name(&child["name"]) {
                        // BETWEEN, SIMILAR TO, ... are keywords here, not operator names; they expand to
                        // comparison operators during analysis.
                        Some(name) if name.chars().any(|c| c.is_ascii_alphabetic()) => {
                            found
                                .operators
                                .extend(COMPARISON_OPERATORS.map(String::from));
                        }
                        Some(name) => found.operators.push(name.to_owned()),
                        None => found
                            .operators
                            .extend(COMPARISON_OPERATORS.map(String::from)),
                    },
                    // `x IN (SELECT ...)`, `x >= ANY (SELECT ...)`: the operator lives on the sublink.
                    "SubLink" => match last_name(&child["oper_name"]) {
                        Some(name) => found.operators.push(name.to_owned()),
                        None => found.operators.push("=".into()),
                    },
                    // `CASE x WHEN ...`, `JOIN ... USING`, `NATURAL JOIN` compare with `=` implicitly.
                    "CaseExpr" if !child["arg"].is_null() => found.operators.push("=".into()),
                    "JoinExpr"
                        if child["is_natural"].as_bool() == Some(true)
                            || child["using_clause"]
                                .as_array()
                                .is_some_and(|u| !u.is_empty()) =>
                    {
                        found.operators.push("=".into());
                    }
                    // `t.f` and `(t).f` may call function `f` on a row (attribute notation). Treat every
                    // referenced name as a possible function; this over-approximates.
                    "ColumnRef" => found.functions.extend(string_names(&child["fields"])),
                    "AIndirection" => found.functions.extend(string_names(&child["indirection"])),
                    "RangeVar" => found
                        .relations
                        .extend(child["relname"].as_str().map(str::to_owned)),
                    "TypeCast" => {
                        if let Some(name) = last_name(&child["type_name"]["names"]) {
                            found.types.push(name.to_owned());
                        }
                    }
                    _ => {}
                }
                walk(child, found);
            }
        }
        Value::Array(items) => items.iter().for_each(|i| walk(i, found)),
        _ => {}
    }
}

const COMPARISON_OPERATORS: [&str; 6] = ["=", "<>", "<", "<=", ">", ">="];

fn string_names(parts: &Value) -> Vec<String> {
    parts
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p["node"]["String"]["sval"].as_str())
        .map(String::from)
        .collect()
}

/// Last element of a qualified name list (`schema.name` → `name`).
fn last_name(parts: &Value) -> Option<&str> {
    parts
        .as_array()
        .and_then(|parts| parts.last())
        .and_then(|last| last["node"]["String"]["sval"].as_str())
}

fn is_side_effect_call(func_call: &Value) -> bool {
    // A function name we cannot read is treated as dangerous.
    last_name(&func_call["funcname"]).is_none_or(is_side_effect_function)
}

/// Functions whose arguments are usually a password, key or connection string; statements calling
/// them are stored masked (ADR-0016, ADR-0018).
const SECRET_FUNCTIONS: &[&str] = &[
    "set_config",
    "crypt",
    "hmac",
    "encrypt",
    "encrypt_iv",
    "decrypt",
    "decrypt_iv",
    "pgp_sym_encrypt",
    "pgp_sym_encrypt_bytea",
    "pgp_sym_decrypt",
    "pgp_sym_decrypt_bytea",
    "pgp_pub_encrypt",
    "pgp_pub_encrypt_bytea",
    "pgp_pub_decrypt",
    "pgp_pub_decrypt_bytea",
    "dblink",
    "dblink_connect",
    "dblink_connect_u",
    "dblink_exec",
    "dblink_send_query",
];

/// Built-in functions that change state even inside a `SELECT`. User-defined functions cannot be
/// known here; the `READ ONLY` transaction (layer 3) and a read-only DB role (layer 4) cover them.
fn is_side_effect_function(name: &str) -> bool {
    const EXACT: &[&str] = &[
        "nextval",
        "setval",
        "set_config",
        "pg_notify",
        "pg_cancel_backend",
        "pg_terminate_backend",
        "pg_reload_conf",
        "pg_rotate_logfile",
        "pg_switch_wal",
        "pg_promote",
        "pg_backup_start",
        "pg_backup_stop",
        "pg_create_restore_point",
        "pg_wal_replay_pause",
        "pg_wal_replay_resume",
        "pg_import_system_collations",
        "pg_log_backend_memory_contexts",
        "pg_drop_replication_slot",
        "pg_copy_physical_replication_slot",
        "pg_copy_logical_replication_slot",
        "pg_replication_slot_advance",
        "pg_logical_slot_get_changes",
        "pg_logical_slot_get_binary_changes",
        "pg_logical_emit_message",
        "txid_current",
        "pg_current_xact_id",
        "pg_rotate_logfile_old",
        "pg_log_standby_snapshot",
        "pg_sync_replication_slots",
        "brin_summarize_new_values",
        "brin_summarize_range",
        "brin_desummarize_range",
        "gin_clean_pending_list",
        "pg_truncate_visibility_map",
        "heap_force_kill",
        "heap_force_freeze",
        "pg_prewarm",
        "lowrite",
        "setseed",
        // Pre-PG15 / pre-PG10 names
        "pg_start_backup",
        "pg_stop_backup",
        "pg_switch_xlog",
        // Run their text argument as a query, which this classifier cannot see.
        "ts_stat",
        "ts_rewrite",
    ];
    const PREFIXES: &[&str] = &[
        "lo_",
        "dblink",
        "pg_advisory_",
        "pg_try_advisory_",
        "pg_file_",
        "pg_stat_reset",
        "pg_create_",
        "pg_replication_origin_",
        // PG18 planner-statistics functions
        "pg_restore_",
        "pg_clear_",
        "pg_stat_statements_reset",
        "pg_buffercache_evict",
        "pg_xlog_replay_",
        "postgres_fdw_disconnect",
        // query_to_xml, table_to_xml_and_xmlschema, ...: run their text argument as a query.
        "query_to_xml",
        "table_to_xml",
        "cursor_to_xml",
        "schema_to_xml",
        "database_to_xml",
    ];
    let name = name.to_ascii_lowercase();
    EXACT.contains(&name.as_str()) || PREFIXES.iter().any(|p| name.starts_with(p))
}

fn span(sql: &str, raw: &RawStmt) -> Result<(usize, usize), ClassifyError> {
    let bad = || ClassifyError::Parse("statement location out of range".into());
    let start = usize::try_from(raw.stmt_location).map_err(|_| bad())?;
    // A length of 0 means "until the end of the input".
    let end = match usize::try_from(raw.stmt_len).map_err(|_| bad())? {
        0 => sql.len(),
        len => start + len,
    };
    if end > sql.len() || !sql.is_char_boundary(start) || !sql.is_char_boundary(end) {
        return Err(bad());
    }
    let text = &sql[start..end];
    let trimmed_start = start + (text.len() - text.trim_start().len());
    Ok((trimmed_start, trimmed_start + text.trim().len()))
}

#[cfg(test)]
mod tests;
