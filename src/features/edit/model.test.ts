import { describe, expect, it } from "vitest";
import type { CellValue, Column, EditTarget } from "../../api";
import { applyResult, buildBatch, editability, emptyEdits, pendingCount, sourceTable, toPgText, type EditState } from "./model";

const col = (name: string, type: string, columnId: number | null, tableOid: number | null = 9): Column => ({ name, type, tableOid, columnId });
const columns = [col("id", "int8", 1), col("note", "text", 2), col("made", "timestamptz", 3)];
const rows: CellValue[][] = [["1", "one", "2026-01-01 00:00:00+00"], ["2", null, null]];
const target: EditTarget = {
  oid: 9, schema: "public", name: "t", primaryKey: [1], problem: null,
  columns: [
    { id: 1, name: "id", type: "bigint", notNull: true, hasDefault: false, identityAlways: false, generated: false, exact: true, comparable: "exact" },
    { id: 2, name: "note", type: "text", notNull: false, hasDefault: false, identityAlways: false, generated: false, exact: true, comparable: "exact" },
    { id: 3, name: "made", type: "timestamp with time zone", notNull: false, hasDefault: true, identityAlways: false, generated: true, exact: false, comparable: null },
  ],
};

describe("grid edit model", () => {
  it("knows when a result comes from one table", () => {
    expect(sourceTable(columns)).toEqual({ table: 9, reason: null });
    expect(sourceTable([...columns, col("x", "int4", null, null)]).reason).toBe("computed-columns");
    expect(sourceTable([col("a", "int4", 1, 1), col("b", "int4", 1, 2)]).reason).toBe("several-tables");
    expect(sourceTable([col("a", "int4", 1), col("a", "int4", 1)]).reason).toBe("duplicate-columns");
  });

  it("decides editability per result and per column", () => {
    const e = editability(columns, rows, target, "read-write");
    expect(e.reason).toBeNull();
    expect(e.columns).toEqual([true, true, false]);
    expect(editability(columns.slice(1), rows.map((r) => r.slice(1)), target, "read-write").reason).toBe("missing-key");
    expect(editability(columns, rows, { ...target, problem: "no-primary-key" }, "read-write").reason).toBe("no-primary-key");
    expect(editability(columns, rows, target, "locked").reason).toBe("locked");
    const blob = [col("id", "int8", 1), col("data", "bytea", 2)];
    expect(editability(blob, [["1", "\\x00"]], target, "read-write").columns).toEqual([true, false]);
  });

  it("turns loaded values into PostgreSQL text input", () => {
    expect([toPgText(null), toPgText(true), toPgText(1.5), toPgText("x"), toPgText([1, null, 'a"b'])])
      .toEqual([null, "true", "1.5", "x", '{1,NULL,"a\\"b"}']);
  });

  it("builds a batch keyed by the primary key with the loaded values of changed cells", () => {
    const state: EditState = { changes: { 0: { 1: "uno" }, 1: { 1: "dos" } }, deleted: [1], inserted: [{ id: "n", values: { 0: "3", 1: null } }] };
    expect(pendingCount(state)).toBe(3);
    expect(buildBatch(columns, rows, target, state)).toEqual({
      table: 9,
      returning: [1, 2, 3],
      edits: [
        { op: "update", key: [{ column: 1, value: "1" }], set: [{ column: 2, value: "uno" }], original: [{ column: 2, value: "one" }] },
        { op: "delete", key: [{ column: 1, value: "2" }] },
        { op: "insert", values: [{ column: 1, value: "3" }, { column: 2, value: null }] },
      ],
    });
  });

  it("applies the result: stored rows replace edited ones, deleted rows go, new rows are added", () => {
    const state: EditState = { changes: { 0: { 1: "uno" } }, deleted: [1], inserted: [{ id: "n", values: { 0: "3" } }] };
    expect(applyResult(rows, state, [["1", "uno", "x"], null, ["3", null, "now"]])).toEqual([["1", "uno", "x"], ["3", null, "now"]]);
    // Without returned rows, the typed values are used.
    expect(applyResult(rows, { ...emptyEdits, changes: { 1: { 1: "dos" } } }, [null])[1]).toEqual(["2", "dos", null]);
  });
});
