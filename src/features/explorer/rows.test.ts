import { describe, expect, it } from "vitest";
import type { Connection, SchemaTree, Workspace } from "../../api";
import type { Loadable } from "../../state/store";
import { buildRows, type Row, type TreeInput } from "./rows";

const conn = (id: string, env: Connection["env"], group = "g"): Connection =>
  ({ id, name: id, group, env, host: `${id}.internal`, port: 5432, database: "app", user: "u", readOnly: false });

const workspace: Workspace = {
  groups: [{ id: "g", name: "Platform", icon: "hub", parent: null, sshHost: null }, { id: "empty", name: "Empty", icon: "folder", parent: null, sshHost: null }],
  connections: [conn("dev", "dev"), conn("prod", "prod")],
};

const rel = (oid: number, schema: string, name: string, kind: "table" | "view" | "sequence" = "table") =>
  ({ oid, schema, name, kind, estimatedRows: null, comment: null });

const tree: SchemaTree = {
  schemas: ["billing", "public"],
  relations: [rel(1, "public", "users"), rel(2, "public", "orders"), rel(3, "public", "active_users", "view"), rel(4, "billing", "invoices"),
    ...Array.from({ length: 5000 }, (_, i) => rel(100 + i, "public", `t${i}`))],
  functions: [{ oid: 9, schema: "billing", name: "close_month", arguments: "", kind: "procedure" }],
};

const input = (over: Partial<TreeInput> = {}): TreeInput => ({
  workspace, treeMode: "groups", envFilter: "all", expanded: { "g:g": true }, query: "", schemas: {}, columns: {}, ...over,
});
const ready = (data: SchemaTree): Loadable<SchemaTree> => ({ status: "ready", data });
const labels = (rows: Row[]) => rows.map((r) =>
  r.kind === "group" ? `G ${r.group.name}` : r.kind === "connection" ? `C ${r.conn.id}` : r.kind === "schema" ? `S ${r.name}`
    : r.kind === "category" ? `K ${r.category}` : r.kind === "relation" ? `R ${r.relation.name}` : r.kind === "function" ? `F ${r.fn.name}`
      : r.kind === "status" ? `status ${r.status}` : r.kind);

describe("explorer rows", () => {
  it("lists groups and connections, empty groups included", () => {
    expect(labels(buildRows(input()))).toEqual(["G Platform", "C dev", "C prod", "G Empty"]);
  });

  it("shows a loading row under an opened connection until its schema arrives", () => {
    const rows = buildRows(input({ expanded: { "g:g": true, "c:dev": true } }));
    expect(rows[2]).toMatchObject({ kind: "status", status: "loading", connectionId: "dev" });
  });

  it("opens public and tables by default and lists every object (no cap)", () => {
    const rows = buildRows(input({ expanded: { "g:g": true, "c:dev": true }, schemas: { dev: ready(tree) } }));
    expect(labels(rows).slice(2, 6)).toEqual(["S billing", "S public", "K tables", "R users"]);
    expect(rows.filter((r) => r.kind === "relation")).toHaveLength(5002);
    expect(labels(rows)).toContain("K views");
    expect(labels(rows)).not.toContain("R active_users");
  });

  it("finds objects in loaded schemas and opens the path to them", () => {
    const rows = buildRows(input({ expanded: {}, query: "invoice", schemas: { dev: ready(tree) } }));
    expect(labels(rows)).toEqual(["G Platform", "C dev", "S billing", "K tables", "R invoices"]);
    expect(rows.map((r) => r.env)).toEqual([undefined, undefined, "dev", "dev", "dev"]);
  });

  it("matches schema-qualified names and functions", () => {
    expect(labels(buildRows(input({ query: "billing.close", schemas: { dev: ready(tree) } })))).toEqual(
      ["G Platform", "C dev", "S billing", "K functions", "F close_month"]);
  });

  it("keeps the full tree of a connection whose name matches", () => {
    const rows = buildRows(input({ query: "dev", expanded: { "c:dev": true }, schemas: { dev: ready(tree) } }));
    expect(labels(rows).slice(0, 4)).toEqual(["G Platform", "C dev", "S billing", "S public"]);
    expect(labels(rows)).not.toContain("C prod");
  });

  it("applies the environment filter to object matches too", () => {
    expect(buildRows(input({ query: "invoice", envFilter: "prod", schemas: { dev: ready(tree) } }))).toEqual([]);
  });

  it("environment view puts connections under their environment", () => {
    expect(labels(buildRows(input({ treeMode: "env" })))).toEqual(["envhead", "C prod", "envhead", "C dev"]);
  });
});
