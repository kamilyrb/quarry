// Result-set export formats (ADR-0025). Pure: they turn the rows the grid already holds into text.
// XLSX (ADR-0030) is binary and written by the backend; its preview shows the cell texts, unescaped.
import type { CellValue, Column } from "../../api";
import { quoteIdent } from "../explorer/SchemaTree";

export type Format = "csv" | "tsv" | "json" | "markdown" | "sql" | "xlsx";
export const FORMATS: Format[] = ["csv", "tsv", "json", "markdown", "sql", "xlsx"];
export const EXTENSION: Record<Format, string> = { csv: "csv", tsv: "tsv", json: "json", markdown: "md", sql: "sql", xlsx: "xlsx" };
/** Formats the backend can stream for every row of a re-run SELECT (ADR-0027, ADR-0030). */
export const ALL_ROWS_FORMATS: Format[] = ["csv", "tsv", "json", "xlsx"];

const text = (v: CellValue): string => (v === null ? "" : typeof v === "string" ? v : JSON.stringify(v));

/** RFC 4180: a field with the delimiter, a quote or a line break is quoted, quotes doubled. NULL is empty. */
export function toDelimited(columns: Column[], rows: CellValue[][], delimiter: "," | "\t", header = true): string {
  const field = (s: string) => (s.includes(delimiter) || /["\r\n]/.test(s) ? `"${s.replace(/"/g, '""')}"` : s);
  const lines = rows.map((r) => r.map((v) => field(text(v))).join(delimiter));
  if (header) lines.unshift(columns.map((c) => field(c.name)).join(delimiter));
  return lines.join("\r\n") + "\r\n";
}

/** One line per row, cells as they will read in the sheet (no CSV quoting); tabs and line breaks shown as spaces. */
export function toCellPreview(columns: Column[], rows: CellValue[][]): string {
  const cell = (s: string) => s.replace(/[\t\r\n]+/g, " ");
  const lines = [columns.map((c) => cell(c.name)), ...rows.map((r) => r.map((v) => cell(text(v))))];
  return lines.map((l) => l.join("\t")).join("\n") + "\n";
}

/** Distinct keys for an object per row (`SELECT a, a` → `a`, `a_2`). */
function keys(columns: Column[]): string[] {
  const seen = new Map<string, number>();
  return columns.map((c) => {
    const n = (seen.get(c.name) ?? 0) + 1;
    seen.set(c.name, n);
    return n === 1 ? c.name : `${c.name}_${n}`;
  });
}

/** An array of objects. Values stay as the grid holds them (int8 and numeric are strings, exactly). */
export function toJson(columns: Column[], rows: CellValue[][]): string {
  const k = keys(columns);
  return JSON.stringify(rows.map((r) => Object.fromEntries(r.map((v, i) => [k[i], v]))), null, 2) + "\n";
}

export function toMarkdown(columns: Column[], rows: CellValue[][]): string {
  const cell = (s: string) => s.replace(/\\/g, "\\\\").replace(/\|/g, "\\|").replace(/\r?\n/g, "<br>");
  const lines = [
    `| ${columns.map((c) => cell(c.name)).join(" | ")} |`,
    `| ${columns.map(() => "---").join(" | ")} |`,
    ...rows.map((r) => `| ${r.map((v) => (v === null ? "NULL" : cell(text(v)))).join(" | ")} |`),
  ];
  return lines.join("\n") + "\n";
}

/** A PostgreSQL array literal body (`{1,"a b",NULL}`), nested arrays included. */
function arrayLiteral(v: CellValue[]): string {
  return `{${v.map((x) => {
    if (x === null) return "NULL";
    if (Array.isArray(x)) return arrayLiteral(x);
    if (typeof x === "string") return `"${x.replace(/\\/g, "\\\\").replace(/"/g, '\\"')}"`;
    return String(x);
  }).join(",")}}`;
}

/** A SQL literal; strings rely on standard_conforming_strings (on in every PostgreSQL since 9.1). */
export function sqlLiteral(v: CellValue): string {
  if (v === null) return "NULL";
  if (typeof v === "boolean") return v ? "TRUE" : "FALSE";
  if (typeof v === "number") return Number.isFinite(v) ? String(v) : `'${String(v)}'`;
  const s = Array.isArray(v) ? arrayLiteral(v) : v;
  return `'${s.replace(/'/g, "''")}'`;
}

/** `schema.table` → each part quoted only where needed. */
export function qualifiedName(name: string): string {
  return name.split(".").map((p) => p.trim()).filter(Boolean).map(quoteIdent).join(".");
}

/** One INSERT per row. Text values are quoted literals; PostgreSQL casts them to the column types. */
export function toSqlInsert(columns: Column[], rows: CellValue[][], table: string): string {
  const target = qualifiedName(table) || "export";
  const cols = columns.map((c) => quoteIdent(c.name)).join(", ");
  return rows.map((r) => `INSERT INTO ${target} (${cols}) VALUES (${r.map(sqlLiteral).join(", ")});`).join("\n") + "\n";
}

export function render(format: Format, columns: Column[], rows: CellValue[][], opts: { table: string; header: boolean }): string {
  switch (format) {
    case "csv": return toDelimited(columns, rows, ",", opts.header);
    case "tsv": return toDelimited(columns, rows, "\t", opts.header);
    case "xlsx": return toCellPreview(columns, rows);
    case "json": return toJson(columns, rows);
    case "markdown": return toMarkdown(columns, rows);
    case "sql": return toSqlInsert(columns, rows, opts.table);
  }
}

/**
 * Columns the grid shows only partly: bytea is a preview of the first 256 bytes, and types without a
 * decoder appear as `<typename>`. Exporting them would silently lose data, so the dialog says so.
 */
export function lossyColumns(columns: Column[], rows: CellValue[][]): string[] {
  return columns
    .filter((c, i) => c.type === "bytea" || rows.some((r) => typeof r[i] === "string" && /^<[a-z_][\w .]*>$/.test(r[i] as string)))
    .map((c) => c.name);
}
