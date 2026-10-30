import { describe, expect, it } from "vitest";
import type { GraphTable, SchemaGraph } from "../../api";
import { buildDiagram, MAX_COLUMNS, MAX_TABLES, nameRoom, selectTables, shortType } from "./graph";
import { layout } from "./layout";

const col = (name: string, extra: Partial<GraphTable["columns"][number]> = {}) =>
  ({ name, type: "int", notNull: true, primaryKey: false, foreignKey: false, ...extra });
const table = (oid: number, name: string, columns = [col("id", { primaryKey: true })]): GraphTable =>
  ({ oid, name, kind: "table", columns });
const end = (schema: string, t: string, oid = 0) => ({ oid, schema, table: t, columns: ["id"] });

// a → b → c → d (chain), x is unrelated, b → ext.tenants (other schema)
const graph: SchemaGraph = {
  schema: "public",
  tables: [table(1, "a"), table(2, "b"), table(3, "c"), table(4, "d"), table(5, "x")],
  foreignKeys: [
    { oid: 10, name: "a_b", from: end("public", "a"), to: end("public", "b") },
    { oid: 11, name: "b_c", from: end("public", "b"), to: end("public", "c") },
    { oid: 12, name: "c_d", from: end("public", "c"), to: end("public", "d") },
    { oid: 13, name: "b_t", from: end("public", "b"), to: end("ext", "tenants") },
  ],
};
const names = (ts: GraphTable[]) => ts.map((x) => x.name);

describe("ER diagram selection", () => {
  it("draws the whole schema when it is small enough", () => {
    expect(names(selectTables(graph, null, 1).tables)).toEqual(["a", "b", "c", "d", "x"]);
    const big = { ...graph, tables: Array.from({ length: MAX_TABLES + 1 }, (_, i) => table(i, `t${i}`)) };
    expect(selectTables(big, null, 1)).toEqual({ tables: [], tooMany: true });
  });

  it("focuses on a table and its neighbours, both directions, up to the depth", () => {
    expect(names(selectTables(graph, "b", 1).tables)).toEqual(["a", "b", "c"]);
    expect(names(selectTables(graph, "a", 2).tables)).toEqual(["a", "b", "c"]);
    expect(names(selectTables(graph, "a", 3).tables)).toEqual(["a", "b", "c", "d"]);
    expect(selectTables(graph, "missing", 1).tables).toEqual([]);
  });

  it("keeps edges between drawn tables and adds stubs for other schemas", () => {
    const d = buildDiagram(graph, selectTables(graph, "b", 1).tables, "all");
    expect(d.edges.map((e) => e.name).sort()).toEqual(["a_b", "b_c", "b_t"]);
    expect(d.nodes.map((n) => n.id)).toEqual(["public.a", "public.b", "public.c", "ext.tenants"]);
    expect(d.nodes[3].table).toBeNull();
  });

  it("lists keys first-class and cuts long tables", () => {
    const wide = table(9, "wide", [col("id", { primaryKey: true }), ...Array.from({ length: 30 }, (_, i) => col(`c${i}`)), col("owner", { foreignKey: true })]);
    const g = { ...graph, tables: [wide] };
    const [all] = buildDiagram(g, [wide], "all").nodes;
    expect(all.columns).toHaveLength(MAX_COLUMNS);
    expect(all.columns.map((c) => c.name)).toContain("owner");
    expect(all.hidden).toBe(32 - MAX_COLUMNS);
    const [keys] = buildDiagram(g, [wide], "keys").nodes;
    expect(keys.columns.map((c) => c.name)).toEqual(["id", "owner"]);
  });

  it("lays boxes out without overlaps and routes every edge", async () => {
    const d = buildDiagram(graph, graph.tables, "all");
    const p = await layout(d.nodes, d.edges);
    for (const [i, a] of p.nodes.entries()) {
      for (const b of p.nodes.slice(i + 1)) {
        const apart = a.x + a.width <= b.x || b.x + b.width <= a.x || a.y + a.height <= b.y || b.y + b.height <= a.y;
        expect(apart, `${a.id} / ${b.id}`).toBe(true);
      }
    }
    expect(p.edges.every((e) => e.points.length >= 2)).toBe(true);
    expect(p.width).toBeGreaterThan(0);
  });

  it("shows short type names and leaves room for them", () => {
    expect(shortType("timestamp without time zone")).toBe("timestamp");
    expect(shortType("timestamp(3) with time zone")).toBe("timestamptz(3)");
    expect(shortType("time with time zone")).toBe("timetz");
    expect(shortType("character varying(255)")).toBe("varchar(255)");
    expect(shortType("character varying[]")).toBe("varchar[]");
    expect(shortType("character(2)")).toBe("char(2)");
    expect(shortType("jsonb")).toBe("jsonb");
    const room = nameRoom(420, "timestamp without time zone");
    expect(room + "timestamp".length + 5).toBeLessThanOrEqual(Math.floor((420 - 28) / 7.4));
  });
});
