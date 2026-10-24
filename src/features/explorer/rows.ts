// The explorer tree as a flat list of visible rows, so it can be virtualized and searched (ADR-0019).
// Pure: everything it needs comes in as arguments.
import { ENVIRONMENTS, type ApiError, type ColumnInfo, type Connection, type DbFunction, type Environment, type Group, type Relation, type RelationKind, type SchemaTree, type Workspace } from "../../api";
import { connectionsInGroup } from "../../safety/environment";
import type { Loadable, TreeMode } from "../../state/store";

export type Category = "tables" | "views" | "foreign" | "sequences" | "functions";
export const CATEGORIES: Category[] = ["tables", "views", "foreign", "sequences", "functions"];
export const CATEGORY_OF: Record<RelationKind, Category> = {
  table: "tables", "partitioned-table": "tables", view: "views", "materialized-view": "views",
  "foreign-table": "foreign", sequence: "sequences",
};

interface Base {
  key: string;
  depth: number;
  /** Environment of the connection a schema-level row belongs to, so it stays visible when scrolled. */
  env?: Environment;
}
export type Row = Base & (
  | { kind: "group"; group: Group; open: boolean; count: number; envs: Environment[] }
  | { kind: "envhead"; env: Environment; open: boolean; count: number }
  | { kind: "connection"; conn: Connection; open: boolean; showPath: boolean }
  | { kind: "status"; connectionId: string; status: "loading" | "error" | "empty"; error?: ApiError; relation?: number }
  | { kind: "schema"; connectionId: string; name: string; open: boolean; count: number }
  | { kind: "category"; connectionId: string; schema: string; category: Category; open: boolean; count: number }
  | { kind: "relation"; connectionId: string; relation: Relation; open: boolean }
  | { kind: "column"; column: ColumnInfo }
  | { kind: "function"; fn: DbFunction }
);

export interface TreeInput {
  workspace: Workspace;
  treeMode: TreeMode;
  envFilter: Environment | "all";
  expanded: Record<string, boolean>;
  query: string;
  schemas: Record<string, Loadable<SchemaTree>>;
  columns: Record<string, Loadable<ColumnInfo[]>>;
}

/** Case-insensitive; `orders` and `public.orders` both match public.orders. */
export function matcher(query: string): ((schema: string, name: string) => boolean) | null {
  const q = query.trim().toLowerCase();
  if (!q) return null;
  return (schema, name) => name.toLowerCase().includes(q) || `${schema}.${name}`.toLowerCase().includes(q);
}

export function buildRows(input: TreeInput): Row[] {
  const { workspace, treeMode, envFilter, expanded, query, schemas, columns } = input;
  const q = query.trim().toLowerCase();
  const match = matcher(query);
  const nameMatches = (c: Connection) => !q || c.name.toLowerCase().includes(q) || c.host.toLowerCase().includes(q);
  const loaded = (id: string) => {
    const s = schemas[id];
    return s?.status === "ready" ? s.data : null;
  };
  const objectsMatch = (id: string) => {
    const tree = loaded(id);
    return !!match && !!tree && (tree.relations.some((r) => match(r.schema, r.name)) || tree.functions.some((f) => match(f.schema, f.name)));
  };
  const visible = (c: Connection) => (envFilter === "all" || c.env === envFilter) && (nameMatches(c) || objectsMatch(c.id));
  const rows: Row[] = [];

  const connection = (c: Connection, depth: number, showPath: boolean) => {
    // Found through its objects only: open it and show just the matches.
    const viaObjects = !!q && !nameMatches(c);
    const open = viaObjects || !!expanded[`c:${c.id}`];
    rows.push({ kind: "connection", key: `c:${c.id}`, depth, conn: c, open, showPath });
    const start = rows.length;
    if (open) schemaRows(c.id, depth + 1, viaObjects ? match : null);
    for (let i = start; i < rows.length; i++) rows[i].env = c.env;
  };

  const schemaRows = (connectionId: string, depth: number, filter: ReturnType<typeof matcher>) => {
    const s = schemas[connectionId];
    if (!s || s.status !== "ready") {
      rows.push({ kind: "status", key: `st:${connectionId}`, depth, connectionId, status: s?.status === "error" ? "error" : "loading", error: s?.status === "error" ? s.error : undefined });
      return;
    }
    const { schemas: names, relations, functions } = s.data;
    if (!names.length) {
      rows.push({ kind: "status", key: `st:${connectionId}`, depth, connectionId, status: "empty" });
      return;
    }
    for (const name of names) {
      const rels = relations.filter((r) => r.schema === name && (!filter || filter(r.schema, r.name)));
      const fns = functions.filter((f) => f.schema === name && (!filter || filter(f.schema, f.name)));
      if (filter && !rels.length && !fns.length) continue;
      const key = `s:${connectionId}:${name}`;
      // `public` (or a lone schema) starts open; the stored flag flips the default.
      const open = !!filter || (names.length === 1 || name === "public") !== !!expanded[key];
      rows.push({ kind: "schema", key, depth, connectionId, name, open, count: rels.length + fns.length });
      if (!open) continue;
      for (const category of CATEGORIES) {
        const items: (Relation | DbFunction)[] = category === "functions" ? fns : rels.filter((r) => CATEGORY_OF[r.kind] === category);
        if (!items.length) continue;
        const ckey = `k:${connectionId}:${name}:${category}`;
        // Tables start open, everything else closed.
        const copen = !!filter || (category === "tables") !== !!expanded[ckey];
        rows.push({ kind: "category", key: ckey, depth: depth + 1, connectionId, schema: name, category, open: copen, count: items.length });
        if (!copen) continue;
        for (const item of items) {
          if ("estimatedRows" in item) relationRows(connectionId, item, depth + 2);
          else rows.push({ kind: "function", key: `f:${connectionId}:${item.oid}`, depth: depth + 2, fn: item });
        }
      }
    }
  };

  const relationRows = (connectionId: string, relation: Relation, depth: number) => {
    const key = `r:${connectionId}:${relation.oid}`;
    const open = relation.kind !== "sequence" && !!expanded[key];
    rows.push({ kind: "relation", key, depth, connectionId, relation, open });
    if (!open) return;
    const cols = columns[`${connectionId}:${relation.oid}`];
    if (!cols || cols.status !== "ready") {
      rows.push({ kind: "status", key: `cs:${key}`, depth: depth + 1, connectionId, relation: relation.oid,
        status: cols?.status === "error" ? "error" : "loading", error: cols?.status === "error" ? cols.error : undefined });
      return;
    }
    for (const column of cols.data) rows.push({ kind: "column", key: `${key}:${column.name}`, depth: depth + 1, column });
  };

  const group = (g: Group, depth: number) => {
    const all = connectionsInGroup(workspace.groups, workspace.connections, g.id);
    // Empty groups stay visible (so a new group can be filled) unless a filter or search is active.
    const filtering = !!q || envFilter !== "all";
    if (!all.some(visible) && (all.length > 0 || filtering)) return;
    const key = `g:${g.id}`;
    const open = !!q || !!expanded[key];
    rows.push({ kind: "group", key, depth, group: g, open, count: all.length, envs: ENVIRONMENTS.filter((e) => all.some((c) => c.env === e)) });
    if (!open) return;
    workspace.groups.filter((s) => s.parent === g.id).forEach((s) => group(s, depth + 1));
    workspace.connections.filter((c) => c.group === g.id && visible(c)).forEach((c) => connection(c, depth + 1, false));
  };

  if (treeMode === "groups") {
    workspace.groups.filter((g) => !g.parent).forEach((g) => group(g, 0));
  } else {
    for (const env of ENVIRONMENTS) {
      const list = workspace.connections.filter((c) => c.env === env && visible(c));
      if (!list.length) continue;
      // Environment sections start open, so the stored flag tracks "collapsed".
      const key = `e-collapsed:${env}`;
      const open = !!q || !expanded[key];
      rows.push({ kind: "envhead", key, depth: 0, env, open, count: list.length });
      if (open) list.forEach((c) => connection(c, 1, true));
    }
  }
  return rows;
}
