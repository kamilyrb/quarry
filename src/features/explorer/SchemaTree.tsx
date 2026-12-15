// Schema rows of the explorer: schemas → object kinds → objects → columns. Loaded lazily from the
// backend's fixed catalog queries, which run on a read-only metadata connection (ADR-0014).
import type { ColumnInfo, DbFunction, RelationKind } from "../../api";
import { Icon } from "../../components/Icon";
import { t, type MessageKey } from "../../i18n";
import { useApp, useSupports } from "../../state/store";
import type { Row } from "./rows";

export const pad = (depth: number) => ({ paddingLeft: 8 + depth * 14 });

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

export function StatusRow({ row }: { row: Extract<Row, { kind: "status" }> }) {
  const { loadSchema, loadColumns } = useApp();
  if (row.status === "loading") {
    return <div className="node muted-node" style={pad(row.depth)}><span className="tw" /><Icon name="progress_activity" small />{t("schema.loading")}</div>;
  }
  if (row.status === "empty") {
    return <div className="node muted-node" style={pad(row.depth)}><span className="tw" />{t("schema.empty")}</div>;
  }
  const retry = () => row.relation === undefined ? loadSchema(row.connectionId, true) : loadColumns(row.connectionId, row.relation);
  return (
    <div className="node muted-node" style={pad(row.depth)} title={row.error?.message}>
      <span className="tw" /><Icon name="error" small style={{ color: "var(--error)" }} />
      <span className="lbl">{t("schema.error")}</span>
      <button className="icon-btn" aria-label={t("schema.retry")} title={t("schema.retry")}
        onClick={(e) => { e.stopPropagation(); void retry(); }}><Icon name="refresh" small /></button>
    </div>
  );
}

export function SchemaRow({ row }: { row: Extract<Row, { kind: "schema" }> }) {
  const { toggleExpanded, openDiagram } = useApp();
  const canDiagram = useSupports(row.connectionId, "diagram");
  return (
    <div className="node" style={pad(row.depth)} onClick={() => toggleExpanded(row.key)} role="treeitem" aria-expanded={row.open}>
      <span className="tw ms">{row.open ? "expand_more" : "chevron_right"}</span>
      <Icon name="schema" small className="gico" /><span className="lbl">{row.name}</span>
      <span className="meta hide-hover">{row.count}</span>
      <span className="acts" onClick={(e) => e.stopPropagation()}>
        {canDiagram && <button className="icon-btn" title={t("diagram.open")} aria-label={t("diagram.open")}
          onClick={() => openDiagram(row.connectionId, row.name)}><Icon name="account_tree" /></button>}
      </span>
    </div>
  );
}

export function CategoryRow({ row }: { row: Extract<Row, { kind: "category" }> }) {
  const toggleExpanded = useApp((s) => s.toggleExpanded);
  return (
    <div className="node" style={pad(row.depth)} onClick={() => toggleExpanded(row.key)} role="treeitem" aria-expanded={row.open}>
      <span className="tw ms">{row.open ? "expand_more" : "chevron_right"}</span>
      <span className="lbl cat">{t(`schema.cat.${row.category}` as MessageKey)}</span>
      <span className="meta">{row.count}</span>
    </div>
  );
}

export function RelationRow({ row }: { row: Extract<Row, { kind: "relation" }> }) {
  const { toggleExpanded, openConsole, openStructure } = useApp();
  const { relation, connectionId } = row;
  const hasColumns = relation.kind !== "sequence";
  const canStructure = useSupports(connectionId, "structure");
  // A new console with the query typed in; the user still runs it (⌘↵).
  const openSelect = () => openConsole(connectionId, { sql: `SELECT * FROM ${quoteIdent(relation.schema)}.${quoteIdent(relation.name)} LIMIT 100;` });
  const structure = () => openStructure(connectionId, { oid: relation.oid, schema: relation.schema, name: relation.name });
  return (
    <div className="node" style={pad(row.depth)} role="treeitem" aria-expanded={hasColumns ? row.open : undefined}
      onClick={() => hasColumns && toggleExpanded(row.key)} onDoubleClick={relation.kind !== "sequence" ? openSelect : canStructure ? structure : undefined}
      title={[relation.comment, t("schema.openHint")].filter(Boolean).join("\n")}>
      <span className="tw ms">{hasColumns ? (row.open ? "expand_more" : "chevron_right") : ""}</span>
      <Icon name={ICON_OF[relation.kind]} small className="gico" />
      <span className="lbl">{relation.name}</span>
      {relation.estimatedRows !== null && relation.estimatedRows > 0 && (
        <span className="meta hide-hover" title={t("schema.estimate")}>~{compactCount(relation.estimatedRows)}</span>
      )}
      <span className="acts" onClick={(e) => e.stopPropagation()} onDoubleClick={(e) => e.stopPropagation()}>
        {relation.kind !== "sequence" && (
          <button className="icon-btn" title={t("schema.select")} aria-label={t("schema.select")} onClick={openSelect}><Icon name="table_view" /></button>
        )}
        {canStructure && <button className="icon-btn" title={t("structure.open")} aria-label={t("structure.open")} onClick={structure}><Icon name="view_column" /></button>}
      </span>
    </div>
  );
}

export function ColumnRow({ column: c, depth }: { column: ColumnInfo; depth: number }) {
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

export function FunctionRow({ fn, depth }: { fn: DbFunction; depth: number }) {
  return (
    <div className="node leaf" style={pad(depth)} title={`${fn.kind} ${fn.schema}.${fn.name}(${fn.arguments})`}>
      <span className="tw" />
      <Icon name={fn.kind === "procedure" ? "play_circle" : "function"} small className="gico" />
      <span className="lbl">{fn.name}<span className="args">({fn.arguments})</span></span>
    </div>
  );
}
