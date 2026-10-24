// Grid editing model (ADR-0026): whether a result can be edited, the pending changes, and the batch
// the backend builds SQL from. Pure; the backend checks everything again.
import type { CellValue, Column, EditBatch, EditTarget, Field } from "../../api";

/** Pending changes of one result. Row indexes refer to the loaded rows. */
export interface EditState {
  /** row → column index → new text value (null = NULL). */
  changes: Record<number, Record<number, string | null>>;
  deleted: number[];
  inserted: { id: string; values: Record<number, string | null> }[];
}

export const emptyEdits: EditState = { changes: {}, deleted: [], inserted: [] };

export const pendingCount = (s: EditState) =>
  Object.keys(s.changes).filter((r) => !s.deleted.includes(Number(r))).length + s.deleted.length + s.inserted.length;

export type NotEditable =
  | "computed-columns" | "several-tables" | "duplicate-columns" | "missing-key"
  | "not-a-table" | "no-primary-key" | "key-type" | "read-only" | "locked";

export interface Editability {
  /** The source table, when every column comes from one. */
  table: number | null;
  reason: NotEditable | null;
  /** Per result column: can the cell be changed. */
  columns: boolean[];
}

/** The table every column comes from, or why there is none. */
export function sourceTable(columns: Column[]): { table: number | null; reason: NotEditable | null } {
  if (!columns.length || columns.some((c) => c.tableOid == null || c.columnId == null || c.columnId <= 0)) {
    return { table: null, reason: "computed-columns" };
  }
  const tables = new Set(columns.map((c) => c.tableOid));
  if (tables.size > 1) return { table: null, reason: "several-tables" };
  if (new Set(columns.map((c) => c.columnId)).size !== columns.length) return { table: null, reason: "duplicate-columns" };
  return { table: columns[0].tableOid!, reason: null };
}

/** The grid holds bytea as a preview and undecodable types as `<type>`: such cells are never written. */
const previewOnly = (c: Column, rows: CellValue[][], i: number) =>
  c.type === "bytea" || rows.some((r) => typeof r[i] === "string" && /^<[a-z_][\w .]*>$/.test(r[i] as string));

export function editability(columns: Column[], rows: CellValue[][], target: EditTarget | null,
  access: "read-write" | "unlocked" | "read-only" | "locked"): Editability {
  const src = sourceTable(columns);
  const none = (reason: NotEditable): Editability => ({ table: src.table, reason, columns: columns.map(() => false) });
  if (src.reason) return none(src.reason);
  if (!target) return none("computed-columns");
  if (target.problem) return none(target.problem as NotEditable);
  if (!target.primaryKey.every((k) => columns.some((c) => c.columnId === k))) return none("missing-key");
  if (access === "read-only" || access === "locked") return none(access);
  return {
    table: src.table,
    reason: null,
    columns: columns.map((c, i) => {
      const t = target.columns.find((x) => x.id === c.columnId);
      return !!t && !t.generated && !t.identityAlways && !previewOnly(c, rows, i);
    }),
  };
}

/** PostgreSQL text input for a loaded value (null stays NULL). */
export function toPgText(v: CellValue): string | null {
  if (v === null) return null;
  if (typeof v === "boolean") return v ? "true" : "false";
  if (typeof v === "number") return String(v);
  if (Array.isArray(v)) return arrayText(v);
  return v;
}

function arrayText(v: CellValue[]): string {
  return `{${v.map((x) => {
    if (x === null) return "NULL";
    if (Array.isArray(x)) return arrayText(x);
    if (typeof x === "string") return `"${x.replace(/\\/g, "\\\\").replace(/"/g, '\\"')}"`;
    return String(x);
  }).join(",")}}`;
}

export function buildBatch(columns: Column[], rows: CellValue[][], target: EditTarget, state: EditState): EditBatch {
  const field = (i: number, value: string | null): Field => ({ column: columns[i].columnId!, value });
  const key = (row: number): Field[] =>
    target.primaryKey.map((k) => {
      const i = columns.findIndex((c) => c.columnId === k);
      return field(i, toPgText(rows[row][i]));
    });
  const edits: EditBatch["edits"] = [];
  for (const r of Object.keys(state.changes).map(Number).sort((a, b) => a - b)) {
    if (state.deleted.includes(r)) continue;
    const cols = Object.keys(state.changes[r]).map(Number);
    if (!cols.length) continue;
    edits.push({
      op: "update",
      key: key(r),
      set: cols.map((i) => field(i, state.changes[r][i])),
      original: cols.map((i) => field(i, toPgText(rows[r][i]))),
    });
  }
  for (const r of [...state.deleted].sort((a, b) => a - b)) edits.push({ op: "delete", key: key(r) });
  for (const ins of state.inserted) {
    edits.push({ op: "insert", values: Object.entries(ins.values).map(([i, v]) => field(Number(i), v)) });
  }
  return { table: target.oid, edits, returning: columns.map((c) => c.columnId!) };
}

/** The rows after a successful apply: stored values for updated and inserted rows, deleted rows gone. */
export function applyResult(rows: CellValue[][], state: EditState, returned: (CellValue[] | null)[]): CellValue[][] {
  const out = rows.map((r) => r);
  let k = 0;
  const updated = Object.keys(state.changes).map(Number).sort((a, b) => a - b)
    .filter((r) => !state.deleted.includes(r) && Object.keys(state.changes[r]).length);
  for (const r of updated) {
    const v = returned[k++];
    // The stored row when the backend sent it (defaults, triggers); otherwise the values as typed.
    out[r] = v ?? out[r].map((x, i) => (i in state.changes[r] ? state.changes[r][i] : x));
  }
  k += state.deleted.length;
  const added = state.inserted.map(() => returned[k++]).filter((v): v is CellValue[] => !!v);
  return [...out.filter((_, i) => !state.deleted.includes(i)), ...added];
}
