//! Structure of one relation (columns, constraints, indexes, references, triggers) and a generated
//! DDL script (ADR-0019). Fixed catalog queries only, on the read-only metadata connection.
//!
//! The metadata connection pins `search_path = pg_catalog, pg_temp`, so every name that
//! `format_type` and the `pg_get_*def` functions print is schema-qualified.

use serde::Serialize;

use super::Session;
use super::metadata::RelationKind;
use crate::error::{AppError, AppResult};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RelationDetails {
    pub oid: u32,
    pub schema: String,
    pub name: String,
    pub kind: RelationKind,
    pub comment: Option<String>,
    pub columns: Vec<ColumnDetail>,
    pub constraints: Vec<ConstraintInfo>,
    pub indexes: Vec<IndexInfo>,
    /// Foreign keys in other tables that point to this one.
    pub referenced_by: Vec<Reference>,
    pub triggers: Vec<TriggerInfo>,
    /// Generated, not dumped: see [`ddl`] for what it leaves out.
    pub ddl: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ColumnDetail {
    pub name: String,
    #[serde(rename = "type")]
    pub type_name: String,
    pub not_null: bool,
    pub primary_key: bool,
    pub foreign_key: bool,
    /// Default expression, or the generation expression when `generated` is set.
    pub default: Option<String>,
    /// `always` or `by-default`.
    pub identity: Option<&'static str>,
    /// `stored` or `virtual`.
    pub generated: Option<&'static str>,
    /// Only when it differs from the type's default collation.
    pub collation: Option<String>,
    pub comment: Option<String>,
    #[serde(skip)]
    quoted: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConstraintInfo {
    pub name: String,
    /// `primary-key`, `unique`, `foreign-key`, `check` or `exclusion`.
    pub kind: &'static str,
    pub definition: String,
    #[serde(skip)]
    quoted: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexInfo {
    pub name: String,
    pub definition: String,
    pub method: String,
    pub unique: bool,
    pub primary: bool,
    /// Created by a primary key, unique or exclusion constraint (not repeated in the DDL).
    pub constraint: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reference {
    pub name: String,
    /// Qualified name of the referencing table.
    pub from: String,
    pub definition: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TriggerInfo {
    pub name: String,
    pub definition: String,
    pub enabled: bool,
    #[serde(skip)]
    quoted: String,
}

struct Head {
    qualified: String,
    schema: String,
    name: String,
    kind: RelationKind,
    comment: Option<String>,
    partition_key: Option<String>,
    view_definition: Option<String>,
    foreign_server: Option<String>,
    row_security: bool,
    force_row_security: bool,
}

struct SequenceInfo {
    type_name: String,
    start: i64,
    increment: i64,
    min: i64,
    max: i64,
    cache: i64,
    cycle: bool,
}

const HEAD: &str = "\
    SELECT quote_ident(n.nspname) || '.' || quote_ident(c.relname), n.nspname, c.relname, c.relkind, \
      obj_description(c.oid, 'pg_class'), pg_get_partkeydef(c.oid), \
      CASE WHEN c.relkind IN ('v', 'm') THEN pg_get_viewdef(c.oid, true) END, \
      (SELECT quote_ident(s.srvname) FROM pg_foreign_table ft JOIN pg_foreign_server s ON s.oid = ft.ftserver \
       WHERE ft.ftrelid = c.oid), \
      c.relrowsecurity, c.relforcerowsecurity \
    FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace WHERE c.oid = $1";

const COLUMNS: &str = "\
    SELECT a.attname, quote_ident(a.attname), format_type(a.atttypid, a.atttypmod), a.attnotnull, \
      EXISTS (SELECT 1 FROM pg_constraint k WHERE k.conrelid = a.attrelid AND k.contype = 'p' AND a.attnum = ANY (k.conkey)), \
      EXISTS (SELECT 1 FROM pg_constraint k WHERE k.conrelid = a.attrelid AND k.contype = 'f' AND a.attnum = ANY (k.conkey)), \
      pg_get_expr(d.adbin, d.adrelid), a.attidentity::text, a.attgenerated::text, \
      CASE WHEN a.attcollation <> 0 AND a.attcollation <> t.typcollation THEN \
        (SELECT quote_ident(cn.nspname) || '.' || quote_ident(co.collname) FROM pg_collation co \
         JOIN pg_namespace cn ON cn.oid = co.collnamespace WHERE co.oid = a.attcollation) END, \
      col_description(a.attrelid, a.attnum) \
    FROM pg_attribute a JOIN pg_type t ON t.oid = a.atttypid \
      LEFT JOIN pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum \
    WHERE a.attrelid = $1 AND a.attnum > 0 AND NOT a.attisdropped \
    ORDER BY a.attnum";

/// Local constraints only (inherited ones belong to the parent). PostgreSQL 18's `NOT NULL`
/// constraints (`n`) are shown on the column instead.
const CONSTRAINTS: &str = "\
    SELECT k.conname, quote_ident(k.conname), k.contype::text, pg_get_constraintdef(k.oid, true) \
    FROM pg_constraint k WHERE k.conrelid = $1 AND k.contype IN ('p', 'u', 'f', 'c', 'x') AND k.conislocal \
    ORDER BY CASE k.contype WHEN 'p' THEN 0 WHEN 'u' THEN 1 WHEN 'f' THEN 2 ELSE 3 END, k.conname";

const INDEXES: &str = "\
    SELECT ic.relname, pg_get_indexdef(i.indexrelid), am.amname, i.indisunique, i.indisprimary, \
      EXISTS (SELECT 1 FROM pg_constraint k WHERE k.conindid = i.indexrelid AND k.conrelid = i.indrelid \
              AND k.contype IN ('p', 'u', 'x')) \
    FROM pg_index i JOIN pg_class ic ON ic.oid = i.indexrelid JOIN pg_am am ON am.oid = ic.relam \
    WHERE i.indrelid = $1 ORDER BY i.indisprimary DESC, ic.relname";

/// Partition-level copies of a foreign key (`conparentid <> 0`) are left out.
const REFERENCED_BY: &str = "\
    SELECT k.conname, quote_ident(n.nspname) || '.' || quote_ident(c.relname), pg_get_constraintdef(k.oid, true) \
    FROM pg_constraint k JOIN pg_class c ON c.oid = k.conrelid JOIN pg_namespace n ON n.oid = c.relnamespace \
    WHERE k.confrelid = $1 AND k.contype = 'f' AND k.conrelid <> k.confrelid AND k.conparentid = 0 \
    ORDER BY 2, 1";

const TRIGGERS: &str = "\
    SELECT t.tgname, pg_get_triggerdef(t.oid, true), t.tgenabled <> 'D', quote_ident(t.tgname) \
    FROM pg_trigger t WHERE t.tgrelid = $1 AND NOT t.tgisinternal ORDER BY 1";

const SEQUENCE: &str = "\
    SELECT format_type(s.seqtypid, NULL), s.seqstart, s.seqincrement, s.seqmin, s.seqmax, s.seqcache, s.seqcycle \
    FROM pg_sequence s WHERE s.seqrelid = $1";

impl Session {
    pub async fn relation_details(&self, relation: u32) -> AppResult<RelationDetails> {
        let mut results = self
            .catalog_queries(
                &[
                    HEAD,
                    COLUMNS,
                    CONSTRAINTS,
                    INDEXES,
                    REFERENCED_BY,
                    TRIGGERS,
                    SEQUENCE,
                ],
                &[&relation],
            )
            .await?
            .into_iter();
        let mut next = || results.next().unwrap_or_default();
        let head_rows = next();
        let gone = || AppError::Invalid("the object no longer exists".into());
        let row = head_rows.first().ok_or_else(gone)?;
        let head = (|| {
            Some(Head {
                qualified: row.try_get(0).ok()?,
                schema: row.try_get(1).ok()?,
                name: row.try_get(2).ok()?,
                kind: RelationKind::from_relkind(row.try_get(3).ok()?)?,
                comment: row.try_get(4).ok()?,
                partition_key: row.try_get(5).ok()?,
                view_definition: row.try_get(6).ok()?,
                foreign_server: row.try_get(7).ok()?,
                row_security: row.try_get(8).ok()?,
                force_row_security: row.try_get(9).ok()?,
            })
        })()
        .ok_or_else(|| AppError::Invalid("not a table, view or sequence".into()))?;
        let columns: Vec<ColumnDetail> = next()
            .iter()
            .filter_map(|r| {
                Some(ColumnDetail {
                    name: r.try_get(0).ok()?,
                    quoted: r.try_get(1).ok()?,
                    type_name: r.try_get(2).ok()?,
                    not_null: r.try_get(3).ok()?,
                    primary_key: r.try_get(4).ok()?,
                    foreign_key: r.try_get(5).ok()?,
                    default: r.try_get(6).ok()?,
                    identity: match r.try_get::<_, String>(7).ok()?.as_str() {
                        "a" => Some("always"),
                        "d" => Some("by-default"),
                        _ => None,
                    },
                    generated: match r.try_get::<_, String>(8).ok()?.as_str() {
                        "s" => Some("stored"),
                        "v" => Some("virtual"),
                        _ => None,
                    },
                    collation: r.try_get(9).ok()?,
                    comment: r.try_get(10).ok()?,
                })
            })
            .collect();
        let constraints: Vec<ConstraintInfo> = next()
            .iter()
            .filter_map(|r| {
                Some(ConstraintInfo {
                    name: r.try_get(0).ok()?,
                    quoted: r.try_get(1).ok()?,
                    kind: match r.try_get::<_, String>(2).ok()?.as_str() {
                        "p" => "primary-key",
                        "u" => "unique",
                        "f" => "foreign-key",
                        "c" => "check",
                        _ => "exclusion",
                    },
                    definition: r.try_get(3).ok()?,
                })
            })
            .collect();
        let indexes: Vec<IndexInfo> = next()
            .iter()
            .filter_map(|r| {
                Some(IndexInfo {
                    name: r.try_get(0).ok()?,
                    definition: r.try_get(1).ok()?,
                    method: r.try_get(2).ok()?,
                    unique: r.try_get(3).ok()?,
                    primary: r.try_get(4).ok()?,
                    constraint: r.try_get(5).ok()?,
                })
            })
            .collect();
        let referenced_by = next()
            .iter()
            .filter_map(|r| {
                Some(Reference {
                    name: r.try_get(0).ok()?,
                    from: r.try_get(1).ok()?,
                    definition: r.try_get(2).ok()?,
                })
            })
            .collect();
        let triggers: Vec<TriggerInfo> = next()
            .iter()
            .filter_map(|r| {
                Some(TriggerInfo {
                    name: r.try_get(0).ok()?,
                    definition: r.try_get(1).ok()?,
                    enabled: r.try_get(2).ok()?,
                    quoted: r.try_get(3).ok()?,
                })
            })
            .collect();
        let sequence_rows = next();
        let sequence = if head.kind == RelationKind::Sequence {
            sequence_rows.first().and_then(|r| {
                Some(SequenceInfo {
                    type_name: r.try_get(0).ok()?,
                    start: r.try_get(1).ok()?,
                    increment: r.try_get(2).ok()?,
                    min: r.try_get(3).ok()?,
                    max: r.try_get(4).ok()?,
                    cache: r.try_get(5).ok()?,
                    cycle: r.try_get(6).ok()?,
                })
            })
        } else {
            None
        };
        let ddl = ddl(
            &head,
            &columns,
            &constraints,
            &indexes,
            &triggers,
            sequence.as_ref(),
        );
        Ok(RelationDetails {
            oid: relation,
            schema: head.schema,
            name: head.name,
            kind: head.kind,
            comment: head.comment,
            columns,
            constraints,
            indexes,
            referenced_by,
            triggers,
            ddl,
        })
    }
}

/// A SQL string literal (`standard_conforming_strings` is on everywhere we connect).
fn literal(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// A readable CREATE script. Left out: ownership, grants, storage parameters, tablespaces, row
/// security policies, partitions, sequence ownership, and the options of foreign tables.
fn ddl(
    head: &Head,
    columns: &[ColumnDetail],
    constraints: &[ConstraintInfo],
    indexes: &[IndexInfo],
    triggers: &[TriggerInfo],
    sequence: Option<&SequenceInfo>,
) -> String {
    let q = &head.qualified;
    let mut out = Vec::new();
    match head.kind {
        RelationKind::View | RelationKind::MaterializedView => {
            let what = if head.kind == RelationKind::View {
                "VIEW"
            } else {
                "MATERIALIZED VIEW"
            };
            let body = head.view_definition.as_deref().unwrap_or("").trim_end();
            let body = body.strip_suffix(';').unwrap_or(body);
            out.push(format!("CREATE {what} {q} AS\n{body};"));
        }
        RelationKind::Sequence => {
            if let Some(s) = sequence {
                out.push(format!(
                    "CREATE SEQUENCE {q}\n    AS {}\n    INCREMENT BY {}\n    MINVALUE {}\n    MAXVALUE {}\n    START WITH {}\n    CACHE {}{};",
                    s.type_name,
                    s.increment,
                    s.min,
                    s.max,
                    s.start,
                    s.cache,
                    if s.cycle { "\n    CYCLE" } else { "" }
                ));
            }
        }
        RelationKind::Table | RelationKind::PartitionedTable | RelationKind::ForeignTable => {
            let width = columns.iter().map(|c| c.quoted.len()).max().unwrap_or(0);
            let mut lines: Vec<String> = columns
                .iter()
                .map(|c| {
                    let mut line = format!("    {:width$} {}", c.quoted, c.type_name);
                    if let Some(coll) = &c.collation {
                        line += &format!(" COLLATE {coll}");
                    }
                    match (c.generated, c.identity, &c.default) {
                        (Some(g), _, Some(expr)) => {
                            line += &format!(" GENERATED ALWAYS AS ({expr}) {}", g.to_uppercase())
                        }
                        (_, Some("always"), _) => line += " GENERATED ALWAYS AS IDENTITY",
                        (_, Some(_), _) => line += " GENERATED BY DEFAULT AS IDENTITY",
                        (_, _, Some(expr)) => line += &format!(" DEFAULT {expr}"),
                        _ => {}
                    }
                    if c.not_null && c.identity.is_none() {
                        line += " NOT NULL";
                    }
                    line
                })
                .collect();
            lines.extend(
                constraints
                    .iter()
                    .map(|k| format!("    CONSTRAINT {} {}", k.quoted, k.definition)),
            );
            let what = if head.kind == RelationKind::ForeignTable {
                "FOREIGN TABLE"
            } else {
                "TABLE"
            };
            let mut stmt = format!("CREATE {what} {q} (\n{}\n)", lines.join(",\n"));
            if let Some(key) = &head.partition_key {
                stmt += &format!(" PARTITION BY {key}");
            }
            if let Some(server) = &head.foreign_server {
                stmt += &format!(" SERVER {server}");
            }
            out.push(stmt + ";");
            if head.row_security {
                let mut rls = format!("ALTER TABLE {q} ENABLE ROW LEVEL SECURITY;");
                if head.force_row_security {
                    rls += &format!("\nALTER TABLE {q} FORCE ROW LEVEL SECURITY;");
                }
                // Without its policies, a replayed table shows non-owners no rows at all.
                out.push(format!("{rls}\n-- Row security policies are not included."));
            }
        }
    }
    let defs: Vec<String> = indexes
        .iter()
        .filter(|i| !i.constraint)
        .map(|i| format!("{};", i.definition))
        .chain(triggers.iter().map(|t| {
            let mut def = format!("{};", t.definition);
            if !t.enabled {
                def += &format!("\nALTER TABLE {q} DISABLE TRIGGER {};", t.quoted);
            }
            def
        }))
        .collect();
    if !defs.is_empty() {
        out.push(defs.join("\n"));
    }
    let what = match head.kind {
        RelationKind::View => "VIEW",
        RelationKind::MaterializedView => "MATERIALIZED VIEW",
        RelationKind::Sequence => "SEQUENCE",
        RelationKind::ForeignTable => "FOREIGN TABLE",
        _ => "TABLE",
    };
    let mut comments: Vec<String> = head
        .comment
        .iter()
        .map(|c| format!("COMMENT ON {what} {q} IS {};", literal(c)))
        .collect();
    comments.extend(columns.iter().filter_map(|c| {
        c.comment
            .as_ref()
            .map(|t| format!("COMMENT ON COLUMN {q}.{} IS {};", c.quoted, literal(t)))
    }));
    if !comments.is_empty() {
        out.push(comments.join("\n"));
    }
    out.join("\n\n") + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn col(name: &str, ty: &str) -> ColumnDetail {
        ColumnDetail {
            name: name.into(),
            quoted: name.into(),
            type_name: ty.into(),
            not_null: false,
            primary_key: false,
            foreign_key: false,
            default: None,
            identity: None,
            generated: None,
            collation: None,
            comment: None,
        }
    }

    fn head(kind: RelationKind) -> Head {
        Head {
            qualified: "public.orders".into(),
            schema: "public".into(),
            name: "orders".into(),
            kind,
            comment: Some("it's orders".into()),
            partition_key: None,
            view_definition: None,
            foreign_server: None,
            row_security: false,
            force_row_security: false,
        }
    }

    #[test]
    fn table_ddl_has_columns_constraints_indexes_and_comments() {
        let columns = [
            ColumnDetail {
                not_null: true,
                identity: Some("by-default"),
                ..col("id", "bigint")
            },
            ColumnDetail {
                not_null: true,
                default: Some("0".into()),
                comment: Some("in EUR".into()),
                ..col("total", "numeric(10,2)")
            },
            ColumnDetail {
                default: Some("(total * 2::numeric)".into()),
                generated: Some("stored"),
                ..col("double", "numeric")
            },
            ColumnDetail {
                quoted: "\"Note\"".into(),
                collation: Some("pg_catalog.\"C\"".into()),
                ..col("Note", "text")
            },
        ];
        let constraints = [ConstraintInfo {
            name: "orders_pkey".into(),
            quoted: "orders_pkey".into(),
            kind: "primary-key",
            definition: "PRIMARY KEY (id)".into(),
        }];
        let indexes = [
            IndexInfo {
                name: "orders_pkey".into(),
                definition: "CREATE UNIQUE INDEX orders_pkey ON public.orders USING btree (id)"
                    .into(),
                method: "btree".into(),
                unique: true,
                primary: true,
                constraint: true,
            },
            IndexInfo {
                name: "orders_total".into(),
                definition: "CREATE INDEX orders_total ON public.orders USING btree (total)".into(),
                method: "btree".into(),
                unique: false,
                primary: false,
                constraint: false,
            },
        ];
        let mut h = head(RelationKind::PartitionedTable);
        h.partition_key = Some("RANGE (id)".into());
        h.row_security = true;
        let text = ddl(&h, &columns, &constraints, &indexes, &[], None);
        assert_eq!(
            text,
            "CREATE TABLE public.orders (\n\
             \x20   id     bigint GENERATED BY DEFAULT AS IDENTITY,\n\
             \x20   total  numeric(10,2) DEFAULT 0 NOT NULL,\n\
             \x20   double numeric GENERATED ALWAYS AS ((total * 2::numeric)) STORED,\n\
             \x20   \"Note\" text COLLATE pg_catalog.\"C\",\n\
             \x20   CONSTRAINT orders_pkey PRIMARY KEY (id)\n\
             ) PARTITION BY RANGE (id);\n\n\
             ALTER TABLE public.orders ENABLE ROW LEVEL SECURITY;\n\
             -- Row security policies are not included.\n\n\
             CREATE INDEX orders_total ON public.orders USING btree (total);\n\n\
             COMMENT ON TABLE public.orders IS 'it''s orders';\n\
             COMMENT ON COLUMN public.orders.total IS 'in EUR';\n"
        );
    }

    #[test]
    fn view_and_sequence_ddl() {
        let mut v = head(RelationKind::View);
        v.comment = None;
        v.view_definition = Some(" SELECT 1 AS one;".into());
        assert_eq!(
            ddl(&v, &[], &[], &[], &[], None),
            "CREATE VIEW public.orders AS\n SELECT 1 AS one;\n"
        );
        let mut s = head(RelationKind::Sequence);
        s.comment = None;
        let seq = SequenceInfo {
            type_name: "bigint".into(),
            start: 1,
            increment: 1,
            min: 1,
            max: i64::MAX,
            cache: 1,
            cycle: true,
        };
        let text = ddl(&s, &[], &[], &[], &[], Some(&seq));
        assert!(
            text.starts_with("CREATE SEQUENCE public.orders\n    AS bigint\n"),
            "{text}"
        );
        assert!(text.ends_with("CYCLE;\n"), "{text}");
    }
}
