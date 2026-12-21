import { describe, expect, it } from "vitest";
import type { ColumnInfo, Relation, SchemaTree } from "../../api";
import { referenced, suggest } from "./complete";

const rel = (oid: number, schema: string, name: string, kind: Relation["kind"] = "table"): Relation => ({ oid, schema, name, kind, estimatedRows: null, comment: null });
const col = (name: string, type = "text"): ColumnInfo => ({ name, type, notNull: false, primaryKey: false, foreignKey: false, default: null, comment: null });
const tree: SchemaTree = {
  schemas: ["public", "billing"],
  relations: [rel(1, "public", "users"), rel(2, "public", "orders"), rel(3, "billing", "users"), rel(4, "public", "Order Items"), rel(5, "public", "active_users", "view"), rel(6, "public", "users_id_seq", "sequence")],
  functions: [{ oid: 9, schema: "public", name: "refund", arguments: "order_id int", kind: "function" }],
};
const loaded: Record<number, ColumnInfo[]> = { 1: [col("id", "int4"), col("email")], 2: [col("id", "int4"), col("user_id", "int4"), col("Total", "numeric")] };
const columnsOf = (r: Relation) => loaded[r.oid];
const at = (sql: string, explicit = false) => suggest(sql.replace("|", ""), sql.indexOf("|"), tree, columnsOf, explicit);
const labels = (s: ReturnType<typeof at>) => s?.options.map((o) => o.label);

describe("schema completion", () => {
  it("finds the tables of the statement under the cursor, by alias", () => {
    const sql = "SELECT 1 FROM billing.users b; SELECT * FROM users u JOIN orders AS o ON true WHERE ";
    const used = referenced(sql, sql.length, tree);
    expect([...used].map(([k, r]) => [k, r.oid])).toEqual([["u", 1], ["o", 2]]);
    expect(referenced("SELECT * FROM users WHERE x", 20, tree).get("users")?.oid).toBe(1);
  });

  it("offers columns after an alias or a table name, quoted when needed", () => {
    const s = at("SELECT o.| FROM users u JOIN orders o ON true");
    expect(labels(s)).toEqual(["id", "user_id", "Total"]);
    expect(s!.options[2].apply).toBe('"Total"');
    expect(labels(at("SELECT users.em| FROM users"))).toEqual(["id", "email"]);
    expect(at("SELECT users.em| FROM users")!.from).toBe("SELECT users.".length);
    expect(labels(at("SELECT billing.users.|"))).toEqual([]);
  });

  it("says which columns it still needs", () => {
    const s = at("SELECT b.| FROM billing.users b");
    expect(s!.options).toEqual([]);
    expect(s!.need.map((r) => r.oid)).toEqual([3]);
  });

  it("offers a schema's relations and functions after the schema", () => {
    expect(labels(at("SELECT * FROM billing.|"))).toEqual(["users"]);
    expect(labels(at("SELECT public.|"))).toEqual(["users", "orders", "Order Items", "active_users", "refund"]);
  });

  it("offers columns of the statement's tables first, then relations, schemas and functions", () => {
    const s = at("SELECT e| FROM users");
    expect(labels(s)!.slice(0, 2)).toEqual(["id", "email"]);
    expect(labels(s)).toEqual(expect.arrayContaining(["orders", "billing", "refund", "active_users"]));
    expect(s!.options.find((o) => o.label === "Order Items")!.apply).toBe('"Order Items"');
    expect(s!.options.find((o) => o.label === "active_users")!.type).toBe("view");
    expect(labels(s)).not.toContain("users_id_seq");
  });

  it("stays quiet until something is typed, unless asked", () => {
    expect(at("SELECT * FROM |")).toBeNull();
    expect(labels(at("SELECT * FROM |", true))).toContain("users");
    expect(at("SELECT nope.|")).toBeNull();
  });
});
