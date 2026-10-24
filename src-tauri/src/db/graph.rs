//! Tables and foreign keys of one schema, for the ER diagram (ADR-0020). Fixed catalog queries on
//! the read-only metadata connection, all in one transaction.

use serde::Serialize;

use super::Session;
use super::metadata::RelationKind;
use crate::error::AppResult;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SchemaGraph {
    pub schema: String,
    pub tables: Vec<GraphTable>,
    /// Every foreign key that starts or ends in the schema; the other end may be in another schema.
    pub foreign_keys: Vec<GraphForeignKey>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphTable {
    pub oid: u32,
    pub name: String,
    pub kind: RelationKind,
    pub columns: Vec<GraphColumn>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphColumn {
    pub name: String,
    #[serde(rename = "type")]
    pub type_name: String,
    pub not_null: bool,
    pub primary_key: bool,
    pub foreign_key: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphForeignKey {
    pub oid: u32,
    pub name: String,
    pub from: GraphEnd,
    pub to: GraphEnd,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphEnd {
    pub oid: u32,
    pub schema: String,
    pub table: String,
    pub columns: Vec<String>,
}

/// Same objects as the explorer: no partitions, sequences or extension members.
const TABLES: &str = "\
    SELECT c.oid, c.relname, c.relkind FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
    WHERE n.nspname = $1 AND c.relkind IN ('r', 'p', 'v', 'm', 'f') AND NOT c.relispartition \
      AND NOT EXISTS (SELECT 1 FROM pg_depend d WHERE d.classid = 'pg_class'::regclass \
                      AND d.objid = c.oid AND d.deptype = 'e') \
    ORDER BY c.relname";

const COLUMNS: &str = "\
    SELECT a.attrelid, a.attname, format_type(a.atttypid, a.atttypmod), a.attnotnull, \
      EXISTS (SELECT 1 FROM pg_constraint k WHERE k.conrelid = a.attrelid AND k.contype = 'p' AND a.attnum = ANY (k.conkey)), \
      EXISTS (SELECT 1 FROM pg_constraint k WHERE k.conrelid = a.attrelid AND k.contype = 'f' AND a.attnum = ANY (k.conkey)) \
    FROM pg_attribute a JOIN pg_class c ON c.oid = a.attrelid JOIN pg_namespace n ON n.oid = c.relnamespace \
    WHERE n.nspname = $1 AND c.relkind IN ('r', 'p', 'v', 'm', 'f') AND NOT c.relispartition \
      AND a.attnum > 0 AND NOT a.attisdropped \
    ORDER BY a.attrelid, a.attnum";

/// Partition-level copies of a foreign key (`conparentid <> 0`) are left out.
const FOREIGN_KEYS: &str = "\
    SELECT k.oid, k.conname, \
      k.conrelid, n.nspname, c.relname, \
      ARRAY (SELECT a.attname::text FROM unnest(k.conkey) WITH ORDINALITY u(num, i) \
             JOIN pg_attribute a ON a.attrelid = k.conrelid AND a.attnum = u.num ORDER BY u.i), \
      k.confrelid, fn.nspname, fc.relname, \
      ARRAY (SELECT a.attname::text FROM unnest(k.confkey) WITH ORDINALITY u(num, i) \
             JOIN pg_attribute a ON a.attrelid = k.confrelid AND a.attnum = u.num ORDER BY u.i) \
    FROM pg_constraint k \
      JOIN pg_class c ON c.oid = k.conrelid JOIN pg_namespace n ON n.oid = c.relnamespace \
      JOIN pg_class fc ON fc.oid = k.confrelid JOIN pg_namespace fn ON fn.oid = fc.relnamespace \
    WHERE k.contype = 'f' AND k.conparentid = 0 AND (n.nspname = $1 OR fn.nspname = $1) \
    ORDER BY c.relname, k.conname";

impl Session {
    pub async fn schema_graph(&self, schema: &str) -> AppResult<SchemaGraph> {
        let mut results = self
            .catalog_queries(&[TABLES, COLUMNS, FOREIGN_KEYS], &[&schema])
            .await?
            .into_iter();
        let mut next = || results.next().unwrap_or_default();
        let mut tables: Vec<GraphTable> = next()
            .iter()
            .filter_map(|r| {
                Some(GraphTable {
                    oid: r.try_get(0).ok()?,
                    name: r.try_get(1).ok()?,
                    kind: RelationKind::from_relkind(r.try_get(2).ok()?)?,
                    columns: vec![],
                })
            })
            .collect();
        let index: std::collections::HashMap<u32, usize> =
            tables.iter().enumerate().map(|(i, t)| (t.oid, i)).collect();
        for r in next() {
            let column = (|| {
                let table = *index.get(&r.try_get::<_, u32>(0).ok()?)?;
                Some((
                    table,
                    GraphColumn {
                        name: r.try_get(1).ok()?,
                        type_name: r.try_get(2).ok()?,
                        not_null: r.try_get(3).ok()?,
                        primary_key: r.try_get(4).ok()?,
                        foreign_key: r.try_get(5).ok()?,
                    },
                ))
            })();
            if let Some((table, column)) = column {
                tables[table].columns.push(column);
            }
        }
        let foreign_keys = next()
            .iter()
            .filter_map(|r| {
                Some(GraphForeignKey {
                    oid: r.try_get(0).ok()?,
                    name: r.try_get(1).ok()?,
                    from: GraphEnd {
                        oid: r.try_get(2).ok()?,
                        schema: r.try_get(3).ok()?,
                        table: r.try_get(4).ok()?,
                        columns: r.try_get(5).ok()?,
                    },
                    to: GraphEnd {
                        oid: r.try_get(6).ok()?,
                        schema: r.try_get(7).ok()?,
                        table: r.try_get(8).ok()?,
                        columns: r.try_get(9).ok()?,
                    },
                })
            })
            .collect();
        Ok(SchemaGraph {
            schema: schema.to_string(),
            tables,
            foreign_keys,
        })
    }
}
