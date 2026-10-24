//! Schema browsing from `pg_catalog` (roadmap: schema tree). Only fixed, read-only catalog queries.

use serde::Serialize;

use super::Session;
use crate::error::AppResult;

/// Everything the explorer shows below a connection, in one round trip per kind.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SchemaTree {
    pub schemas: Vec<String>,
    pub relations: Vec<Relation>,
    pub functions: Vec<Function>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Relation {
    pub oid: u32,
    pub schema: String,
    pub name: String,
    pub kind: RelationKind,
    /// Planner estimate (`reltuples`); `None` if the table was never analyzed.
    pub estimated_rows: Option<i64>,
    pub comment: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum RelationKind {
    Table,
    PartitionedTable,
    View,
    MaterializedView,
    ForeignTable,
    Sequence,
}

impl RelationKind {
    pub(super) fn from_relkind(c: i8) -> Option<Self> {
        Some(match c as u8 {
            b'r' => Self::Table,
            b'p' => Self::PartitionedTable,
            b'v' => Self::View,
            b'm' => Self::MaterializedView,
            b'f' => Self::ForeignTable,
            b'S' => Self::Sequence,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Function {
    pub oid: u32,
    pub schema: String,
    pub name: String,
    pub arguments: String,
    /// `function`, `procedure`, `aggregate` or `window`.
    pub kind: &'static str,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ColumnInfo {
    pub name: String,
    #[serde(rename = "type")]
    pub type_name: String,
    pub not_null: bool,
    pub primary_key: bool,
    pub foreign_key: bool,
    pub default: Option<String>,
    pub comment: Option<String>,
}

/// Schemas the user works with: system schemas and temp/toast namespaces are left out.
macro_rules! user_schema {
    () => {
        "n.nspname NOT IN ('pg_catalog', 'information_schema') \
         AND n.nspname NOT LIKE 'pg\\_toast%' AND n.nspname NOT LIKE 'pg\\_temp\\_%'"
    };
}

const SCHEMAS: &str = concat!(
    "SELECT n.nspname FROM pg_namespace n WHERE ",
    user_schema!(),
    " ORDER BY 1"
);

/// Partitions are left out (their parent is listed); so are objects that belong to an extension.
const RELATIONS: &str = concat!(
    "SELECT c.oid, n.nspname, c.relname, c.relkind, \
       CASE WHEN c.reltuples < 0 THEN NULL ELSE c.reltuples::bigint END, obj_description(c.oid, 'pg_class') \
     FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace WHERE ",
    user_schema!(),
    " AND c.relkind IN ('r', 'p', 'v', 'm', 'f', 'S') AND NOT c.relispartition \
       AND NOT EXISTS (SELECT 1 FROM pg_depend d WHERE d.classid = 'pg_class'::regclass \
                       AND d.objid = c.oid AND d.deptype = 'e') \
     ORDER BY n.nspname, c.relname"
);

const FUNCTIONS: &str = concat!(
    "SELECT p.oid, n.nspname, p.proname, pg_get_function_identity_arguments(p.oid), p.prokind \
     FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace WHERE ",
    user_schema!(),
    " AND NOT EXISTS (SELECT 1 FROM pg_depend d WHERE d.classid = 'pg_proc'::regclass \
                      AND d.objid = p.oid AND d.deptype = 'e') \
     ORDER BY n.nspname, p.proname, 4"
);

const COLUMNS: &str = "\
    SELECT a.attname, format_type(a.atttypid, a.atttypmod), a.attnotnull, \
      EXISTS (SELECT 1 FROM pg_constraint k WHERE k.conrelid = a.attrelid AND k.contype = 'p' AND a.attnum = ANY (k.conkey)), \
      EXISTS (SELECT 1 FROM pg_constraint k WHERE k.conrelid = a.attrelid AND k.contype = 'f' AND a.attnum = ANY (k.conkey)), \
      pg_get_expr(d.adbin, d.adrelid), col_description(a.attrelid, a.attnum) \
    FROM pg_attribute a LEFT JOIN pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum \
    WHERE a.attrelid = $1 AND a.attnum > 0 AND NOT a.attisdropped \
    ORDER BY a.attnum";

impl Session {
    pub async fn schema_tree(&self) -> AppResult<SchemaTree> {
        let schemas = self
            .catalog_query(SCHEMAS, &[])
            .await?
            .iter()
            .map(|r| r.get(0))
            .collect();
        let relations = self
            .catalog_query(RELATIONS, &[])
            .await?
            .iter()
            .filter_map(|r| {
                Some(Relation {
                    oid: r.get(0),
                    schema: r.get(1),
                    name: r.get(2),
                    kind: RelationKind::from_relkind(r.get(3))?,
                    estimated_rows: r.get(4),
                    comment: r.get(5),
                })
            })
            .collect();
        let functions = self
            .catalog_query(FUNCTIONS, &[])
            .await?
            .iter()
            .map(|r| Function {
                oid: r.get(0),
                schema: r.get(1),
                name: r.get(2),
                arguments: r.get(3),
                kind: match r.get::<_, i8>(4) as u8 {
                    b'p' => "procedure",
                    b'a' => "aggregate",
                    b'w' => "window",
                    _ => "function",
                },
            })
            .collect();
        Ok(SchemaTree {
            schemas,
            relations,
            functions,
        })
    }

    pub async fn columns(&self, relation: u32) -> AppResult<Vec<ColumnInfo>> {
        Ok(self
            .catalog_query(COLUMNS, &[&relation])
            .await?
            .iter()
            .map(|r| ColumnInfo {
                name: r.get(0),
                type_name: r.get(1),
                not_null: r.get(2),
                primary_key: r.get(3),
                foreign_key: r.get(4),
                default: r.get(5),
                comment: r.get(6),
            })
            .collect())
    }
}
