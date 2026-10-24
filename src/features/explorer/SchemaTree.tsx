// Schema tree below a connection: schemas → object kinds → objects → columns. Loaded lazily from
// the backend's fixed catalog queries, which run read-only on read-only sessions (ADR-0014).
import { useEffect } from "react";
import type { ColumnInfo, DbFunction, Relation, RelationKind } from "../../api";
import { Icon } from "../../components/Icon";
import { t, type MessageKey } from "../../i18n";
import { useApp } from "../../state/store";

const pad = (depth: number) => ({ paddingLeft: 8 + depth * 14 });
/** Keeps very large schemas responsive until the tree is virtualized. */
const MAX_ITEMS = 500;

type Category = "tables" | "views" | "foreign" | "sequences" | "functions";
const CATEGORY_OF: Record<RelationKind, Category> = {
  table: "tables", "partitioned-table": "tables", view: "views", "materialized-view": "views",
  "foreign-table": "foreign", sequence: "sequences",
};
const ICON_OF: Record<RelationKind, string> = {
  table: "table", "partitioned-table": "table_view", view: "visibility", "materialized-view": "dataset",
  "foreign-table": "cloud", sequence: "format_list_numbered",
};

/** `"my schema"."Orders"` style quoting, only where PostgreSQL needs it. */
export function quoteIdent(name: string): string {
  return /^[a-z_][a-z0-9_$]*$/.test(name) ? name : `"${name.replace(/"/g, '""')}"`;
}

export function compactCount(n: number): string {
  if (n < 1000) return String(n);
  if (n < 1_000_000) return `${(n / 1000).toFixed(n < 10_000 ? 1 : 0).replace(/\.0$/, "")}k`;
  return `${(n / 1_000_000).toFixed(n < 10_000_000 ? 1 : 0).replace(/\.0$/, "")}M`;
}

export function SchemaBranch({ connectionId, depth }: { connectionId: string; depth: number }) {
  const schema = useApp((s) => s.schemas[connectionId]);
  const loadSchema = useApp((s) => s.loadSchema);
  useEffect(() => { void loadSchema(connectionId); }, [connectionId, loadSchema]);

  if (!schema || schema.status === "loading") {
    return <div className="node muted-node" style={pad(depth)}><span className="tw" /><Icon name="progress_activity" small />{t("schema.loading")}</div>;
  }
  if (schema.status === "error") {
    return (
      <div className="node muted-node" style={pad(depth)} title={schema.error.message}>
        <span className="tw" /><Icon name="error" small style={{ color: "var(--error)" }} />
        <span className="lbl">{t("schema.error")}</span>
        <button className="icon-btn" aria-label={t("schema.retry")} title={t("schema.retry")}
          onClick={(e) => { e.stopPropagation(); void loadSchema(connectionId, true); }}><Icon name="refresh" small /></button>
      </div>
    );
  }
  const { schemas, relations, functions } = schema.data;
  if (!schemas.length) return <div className="node muted-node" style={pad(depth)}><span className="tw" />{t("schema.empty")}</div>;
  return <>{schemas.map((name) => (
    <SchemaNode key={name} connectionId={connectionId} name={name} depth={depth} only={schemas.length === 1}
      relations={relations.filter((r) => r.schema === name)} functions={functions.filter((f) => f.schema === name)} />
  ))}</>;
}

function SchemaNode({ connectionId, name, depth, only, relations, functions }: {
  connectionId: string; name: string; depth: number; only: boolean; relations: Relation[]; functions: DbFunction[];
}) {
  const { expanded, toggleExpanded } = useApp();
  // `public` (or a lone schema) starts open; the stored flag flips the default.
  const key = `s:${connectionId}:${name}`;
  const open = (only || name === "public") !== !!expanded[key];
  const groups: [Category, Relation[] | DbFunction[]][] = [
    ["tables", relations.filter((r) => CATEGORY_OF[r.kind] === "tables")],
    ["views", relations.filter((r) => CATEGORY_OF[r.kind] === "views")],
    ["foreign", relations.filter((r) => CATEGORY_OF[r.kind] === "foreign")],
    ["sequences", relations.filter((r) => CATEGORY_OF[r.kind] === "sequences")],
    ["functions", functions],
  ];
  return (
    <>
      <div className="node" style={pad(depth)} onClick={() => toggleExpanded(key)} role="treeitem" aria-expanded={open}>
        <span className="tw ms">{open ? "expand_more" : "chevron_right"}</span>
        <Icon name="schema" small className="gico" /><span className="lbl">{name}</span>
        <span className="meta">{relations.length + functions.length}</span>
      </div>
      {open && groups.filter(([, items]) => items.length).map(([cat, items]) => (
        <CategoryNode key={cat} connectionId={connectionId} schema={name} category={cat} items={items} depth={depth + 1} />
      ))}
    </>
  );
}

function CategoryNode({ connectionId, schema, category, items, depth }: {
  connectionId: string; schema: string; category: Category; items: Relation[] | DbFunction[]; depth: number;
}) {
  const { expanded, toggleExpanded } = useApp();
  const key = `k:${connectionId}:${schema}:${category}`;
  // Tables start open, everything else closed.
  const open = (category === "tables") !== !!expanded[key];
  const shown = items.slice(0, MAX_ITEMS);
  return (
    <>
      <div className="node" style={pad(depth)} onClick={() => toggleExpanded(key)} role="treeitem" aria-expanded={open}>
        <span className="tw ms">{open ? "expand_more" : "chevron_right"}</span>
        <span className="lbl cat">{t(`schema.cat.${category}` as MessageKey)}</span>
        <span className="meta">{items.length}</span>
      </div>
      {open && shown.map((item) => "kind" in item && "estimatedRows" in item
        ? <RelationNode key={item.oid} connectionId={connectionId} relation={item} depth={depth + 1} />
        : <FunctionNode key={item.oid} fn={item as DbFunction} depth={depth + 1} />)}
      {open && items.length > MAX_ITEMS && (
        <div className="node muted-node" style={pad(depth + 1)}><span className="tw" />{t("schema.more", { count: items.length - MAX_ITEMS })}</div>
      )}
    </>
  );
}

function RelationNode({ connectionId, relation, depth }: { connectionId: string; relation: Relation; depth: number }) {
  const { expanded, toggleExpanded, openConsole, tabs, setTabSql } = useApp();
  const key = `r:${connectionId}:${relation.oid}`;
  const open = !!expanded[key];
  const hasColumns = relation.kind !== "sequence";
  const openSelect = () => {
    // A new console with the query typed in; the user still runs it (⌘↵).
    openConsole(connectionId, { forceNew: tabs.some((x) => x.connectionId === connectionId) });
    const tab = useApp.getState().tabs.find((x) => x.id === useApp.getState().activeTabId);
    if (tab) setTabSql(tab.id, `SELECT * FROM ${quoteIdent(relation.schema)}.${quoteIdent(relation.name)} LIMIT 100;`);
  };
  return (
    <>
      <div className="node" style={pad(depth)} role="treeitem" aria-expanded={hasColumns ? open : undefined}
        onClick={() => hasColumns && toggleExpanded(key)} onDoubleClick={openSelect}
        title={[relation.comment, t("schema.openHint")].filter(Boolean).join("\n")}>
        <span className="tw ms">{hasColumns ? (open ? "expand_more" : "chevron_right") : ""}</span>
        <Icon name={ICON_OF[relation.kind]} small className="gico" />
        <span className="lbl">{relation.name}</span>
        {relation.estimatedRows !== null && relation.estimatedRows > 0 && (
          <span className="meta" title={t("schema.estimate")}>~{compactCount(relation.estimatedRows)}</span>
        )}
      </div>
      {open && <Columns connectionId={connectionId} relation={relation.oid} depth={depth + 1} />}
    </>
  );
}

function Columns({ connectionId, relation, depth }: { connectionId: string; relation: number; depth: number }) {
  const columns = useApp((s) => s.columns[`${connectionId}:${relation}`]);
  const loadColumns = useApp((s) => s.loadColumns);
  useEffect(() => { void loadColumns(connectionId, relation); }, [connectionId, relation, loadColumns]);
  if (!columns || columns.status === "loading") {
    return <div className="node muted-node" style={pad(depth)}><span className="tw" />{t("schema.loading")}</div>;
  }
  if (columns.status === "error") {
    return <div className="node muted-node" style={pad(depth)} title={columns.error.message}><span className="tw" />{t("schema.error")}</div>;
  }
  return <>{columns.data.map((c) => <ColumnNode key={c.name} column={c} depth={depth} />)}</>;
}

function ColumnNode({ column: c, depth }: { column: ColumnInfo; depth: number }) {
  const icon = c.primaryKey ? "key" : c.foreignKey ? "link" : "view_column";
  const title = [c.type, c.notNull ? "NOT NULL" : null, c.default ? `DEFAULT ${c.default}` : null, c.comment].filter(Boolean).join(" · ");
  return (
    <div className="node leaf" style={pad(depth)} title={title}>
      <span className="tw" />
      <Icon name={icon} small className={c.primaryKey ? "pk" : "gico"} />
      <span className="lbl">{c.name}</span>
      <span className="meta mono">{c.type}{c.notNull ? "" : "?"}</span>
    </div>
  );
}

function FunctionNode({ fn, depth }: { fn: DbFunction; depth: number }) {
  return (
    <div className="node leaf" style={pad(depth)} title={`${fn.kind} ${fn.schema}.${fn.name}(${fn.arguments})`}>
      <span className="tw" />
      <Icon name={fn.kind === "procedure" ? "play_circle" : "function"} small className="gico" />
      <span className="lbl">{fn.name}<span className="args">({fn.arguments})</span></span>
    </div>
  );
}
