import { describe, expect, it } from "vitest";
import type { Connection, SchemaTree } from "../../api";
import { buildItems, rank, score, type Item } from "./items";

const noop = () => {};
const item = (label: string, kind: Item["kind"] = "table", detail?: string): Item => ({ id: label, kind, label, detail, icon: "x", run: noop });

describe("palette ranking", () => {
  it("prefers prefix, then word-start, then inner substring, then subsequence", () => {
    const s = (q: string, t: string) => score(q, t) ?? -1;
    expect(s("ord", "orders")).toBeGreaterThan(s("ord", "public.orders"));
    expect(s("ord", "public.orders")).toBeGreaterThan(s("ord", "border"));
    expect(s("ord", "border")).toBeGreaterThan(s("pbo", "public.orders"));
    expect(score("xyz", "orders")).toBeNull();
  });

  it("ranks across kinds and searches the detail too", () => {
    const items = [item("public.orders"), item("prod", "connection", "Platform db.internal"), item("order_lines"), item("Orders of a user", "saved")];
    expect(rank(items, "order").map((i) => i.label)).toEqual(["order_lines", "Orders of a user", "public.orders"]);
    expect(rank(items, "platform").map((i) => i.label)).toEqual(["prod"]);
    expect(rank(items, "").length).toBe(4);
  });
});

describe("palette entries", () => {
  const conn = (id: string, env: Connection["env"]): Connection =>
    ({ id, name: id, group: "g", env, host: `${id}.internal`, port: 5432, database: "app", user: "u", readOnly: false });
  const tree: SchemaTree = { schemas: ["public"], relations: [{ oid: 1, schema: "public", name: "users", kind: "table", estimatedRows: null, comment: null }], functions: [] };

  it("lists connections, health, and the tables and diagrams of loaded schemas, each with its environment", () => {
    const calls: string[] = [];
    const items = buildItems(
      { connections: [conn("prod", "prod"), conn("dev", "dev")], groupPath: () => "Platform", schemas: { prod: { status: "ready", data: tree } }, saved: [], activeConnectionId: null },
      { openConsole: (id) => calls.push(`console:${id}`), openStructure: (id, r) => calls.push(`structure:${id}:${r.name}`), openDiagram: noop, openHealth: noop, openSaved: noop, general: [] },
    );
    const table = items.find((i) => i.label === "public.users")!;
    expect(table.env).toBe("prod");
    table.run();
    items.find((i) => i.id === "c:dev")!.run();
    expect(calls).toEqual(["structure:prod:users", "console:dev"]);
    expect(items.some((i) => i.label === "ER diagram: public")).toBe(true);
    expect(items.filter((i) => i.kind === "table")).toHaveLength(1);
  });

  it("leaves out what the connection's engine cannot do", () => {
    const items = buildItems(
      { connections: [conn("prod", "prod")], groupPath: () => "Platform", schemas: { prod: { status: "ready", data: tree } }, saved: [], activeConnectionId: null,
        supports: (_c, capability) => capability === "diagram" },
      { openConsole: noop, openStructure: noop, openDiagram: noop, openHealth: noop, openSaved: noop, general: [] },
    );
    expect(items.map((i) => i.kind)).toEqual(["connection", "schema"]);
  });
});
