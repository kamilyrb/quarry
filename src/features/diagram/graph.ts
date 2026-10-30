// What the ER diagram draws (ADR-0020): which tables, which columns, which edges, and the box sizes
// the layout engine needs. Pure, so it can be tested without a browser.
import type { GraphTable, SchemaGraph } from "../../api";

/** Above this, the whole schema is not drawn at once: the user picks a table to focus on. */
export const MAX_TABLES = 80;
/** Columns listed per box before "+N more" (keys are always listed). */
export const MAX_COLUMNS = 12;

export const HEADER = 30;
export const ROW = 20;
const CHAR = 7.4;
const PAD = 28;
const MAX_WIDTH = 420;

const SHORT_TYPES: [RegExp, string][] = [
  [/^timestamp(\(\d+\))? without time zone/, "timestamp$1"],
  [/^timestamp(\(\d+\))? with time zone/, "timestamptz$1"],
  [/^time(\(\d+\))? without time zone/, "time$1"],
  [/^time(\(\d+\))? with time zone/, "timetz$1"],
  [/^character varying/, "varchar"],
  [/^character/, "char"],
  [/^double precision/, "float8"],
  [/^boolean/, "bool"],
  [/^bit varying/, "varbit"],
];

/** `format_type` names as a box shows them: `timestamp without time zone` → `timestamp`, `character varying(80)` → `varchar(80)`. */
export function shortType(type: string): string {
  for (const [re, short] of SHORT_TYPES) if (re.test(type)) return type.replace(re, short);
  return type;
}

/** Characters of a column name that fit next to its type in a box `width` wide; the rest is cut with "…". */
export function nameRoom(width: number, type: string): number {
  return Math.max(4, Math.floor((width - PAD) / CHAR) - shortType(type).length - 5);
}

export type ColumnMode = "all" | "keys";

export interface DiagramNode {
  id: string;
  /** null for a table in another schema that a foreign key points to or from. */
  table: GraphTable | null;
  label: string;
  columns: GraphTable["columns"];
  hidden: number;
  width: number;
  height: number;
}

export interface DiagramEdge {
  id: string;
  name: string;
  source: string;
  target: string;
  label: string;
}

export interface Selection {
  /** All tables, or the focus table and its neighbours. */
  tables: GraphTable[];
  tooMany: boolean;
}

const key = (schema: string, table: string) => `${schema}.${table}`;

/** Tables within `depth` foreign-key hops of `focus` (in either direction), or every table if no focus. */
export function selectTables(graph: SchemaGraph, focus: string | null, depth: number): Selection {
  if (!focus) {
    return graph.tables.length > MAX_TABLES ? { tables: [], tooMany: true } : { tables: graph.tables, tooMany: false };
  }
  const local = new Map(graph.tables.map((t) => [t.name, t]));
  if (!local.has(focus)) return { tables: [], tooMany: false };
  const seen = new Set([focus]);
  let frontier = [focus];
  for (let d = 0; d < depth; d++) {
    const next: string[] = [];
    for (const name of frontier) {
      for (const fk of graph.foreignKeys) {
        const ends = [fk.from, fk.to].filter((e) => e.schema === graph.schema);
        if (!ends.some((e) => e.table === name)) continue;
        for (const e of ends) {
          if (!seen.has(e.table) && local.has(e.table)) {
            seen.add(e.table);
            next.push(e.table);
          }
        }
      }
    }
    frontier = next;
  }
  return { tables: graph.tables.filter((t) => seen.has(t.name)), tooMany: false };
}

export function buildDiagram(graph: SchemaGraph, tables: GraphTable[], mode: ColumnMode): { nodes: DiagramNode[]; edges: DiagramEdge[] } {
  const shown = new Set(tables.map((t) => key(graph.schema, t.name)));
  const nodes: DiagramNode[] = tables.map((t) => {
    const keys = t.columns.filter((c) => c.primaryKey || c.foreignKey);
    const rest = t.columns.filter((c) => !c.primaryKey && !c.foreignKey);
    const listed = mode === "keys" ? keys : [...keys, ...rest.slice(0, Math.max(0, MAX_COLUMNS - keys.length))];
    // Keep the table's own column order among the listed ones.
    const columns = t.columns.filter((c) => listed.includes(c));
    return sized({ id: key(graph.schema, t.name), table: t, label: t.name, columns, hidden: t.columns.length - columns.length });
  });
  const edges: DiagramEdge[] = [];
  const external = new Map<string, DiagramNode>();
  for (const fk of graph.foreignKeys) {
    const from = key(fk.from.schema, fk.from.table);
    const to = key(fk.to.schema, fk.to.table);
    const fromShown = shown.has(from), toShown = shown.has(to);
    if (!fromShown && !toShown) continue;
    // An end in this schema that is not selected drops the edge; one in another schema gets a stub box.
    if ((!fromShown && fk.from.schema === graph.schema) || (!toShown && fk.to.schema === graph.schema)) continue;
    for (const id of [from, to]) {
      if (!shown.has(id) && !external.has(id)) external.set(id, sized({ id, table: null, label: id, columns: [], hidden: 0 }));
    }
    edges.push({ id: `fk:${fk.oid}`, name: fk.name, source: from, target: to, label: `${fk.from.columns.join(", ")} → ${fk.to.columns.join(", ")}` });
  }
  return { nodes: [...nodes, ...external.values()], edges };
}

function sized(n: Omit<DiagramNode, "width" | "height">): DiagramNode {
  const longest = Math.max(
    n.label.length + 4,
    ...n.columns.map((c) => c.name.length + shortType(c.type).length + 5),
    n.hidden ? 12 : 0,
  );
  const rows = n.columns.length + (n.hidden ? 1 : 0);
  return { ...n, width: Math.min(MAX_WIDTH, Math.max(140, Math.round(longest * CHAR + PAD))), height: HEADER + rows * ROW + (rows ? 8 : 0) };
}
