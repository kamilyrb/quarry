import { describe, expect, it } from "vitest";
import { createMockApi, mockClassify, mockMask } from "./mock";

describe("mock backend", () => {
  it("opens prod read-only and rejects writes like the real backend", async () => {
    const api = createMockApi();
    expect((await api.connect("prod")).mode).toBe("read-only");
    await expect(api.executeQuery("prod", "DELETE FROM users")).rejects.toMatchObject({ code: "read_only_violation", kind: "write" });
    expect((await api.executeQuery("prod", "SELECT 1")).rows.length).toBeGreaterThan(0);
  });

  it("opens dev read-write", async () => {
    const api = createMockApi();
    expect((await api.connect("dev")).mode).toBe("read-write");
    expect((await api.executeQuery("dev", "UPDATE t SET a = 1")).rowsAffected).toBe(1);
  });

  it("requires a session and a single statement", async () => {
    const api = createMockApi();
    await expect(api.executeQuery("dev", "SELECT 1")).rejects.toMatchObject({ code: "not_connected" });
    await api.connect("dev");
    await expect(api.executeQuery("dev", "SELECT 1; SELECT 2")).rejects.toMatchObject({ code: "multiple_statements" });
  });

  it("flags risky statements", () => {
    expect(mockClassify("delete from t")[0].risks).toEqual(["delete-without-where"]);
    expect(mockClassify(" select 1 ; drop table t")[1]).toMatchObject({ kind: "ddl", risks: ["drop"], start: 12 });
  });

  it("requires unique connection names", async () => {
    const api = createMockApi();
    const dev = (await api.getWorkspace()).connections.find((c) => c.id === "dev")!;
    await expect(api.upsertConnection({ ...dev, id: "new", name: "PROD" }, null)).rejects.toMatchObject({ code: "invalid" });
  });

  it("refuses to lower safety without the typed confirmation", async () => {
    const api = createMockApi();
    const prod = (await api.getWorkspace()).connections.find((c) => c.id === "prod")!;
    await expect(api.upsertConnection({ ...prod, env: "dev" }, null)).rejects.toMatchObject({ code: "confirmation_required" });
    await expect(api.confirmConnectionChange({ ...prod, env: "dev" }, "nope", null)).rejects.toMatchObject({ code: "confirmation_required" });
    const ws = await api.confirmConnectionChange({ ...prod, env: "dev" }, prod.name, null);
    expect(ws.connections.find((c) => c.id === "prod")!.env).toBe("dev");
    const prodEu = ws.connections.find((c) => c.id === "prod-eu")!;
    await expect(api.upsertConnection({ ...prodEu, host: "elsewhere" }, null)).rejects.toMatchObject({ code: "confirmation_required" });
  });

  it("deletes connections (prod needs the name) and only empty groups", async () => {
    const api = createMockApi();
    await expect(api.deleteConnection("prod", null)).rejects.toMatchObject({ code: "confirmation_required" });
    const ws = await api.deleteConnection("prod", "prod");
    expect(ws.connections.some((c) => c.id === "prod")).toBe(false);
    await api.deleteConnection("dev", null);
    await expect(api.deleteGroup("platform")).rejects.toMatchObject({ code: "invalid" });
    await api.deleteConnection("local", null);
    expect((await api.deleteGroup("personal")).groups.some((g) => g.id === "personal")).toBe(false);
  });

  it("records history like the backend: masked on prod, folded repeats, blocked statements", async () => {
    const api = createMockApi();
    await api.connect("dev");
    await api.connect("prod");
    await api.executeQuery("dev", "SELECT 1");
    await api.executeQuery("dev", "SELECT 1;");
    await api.executeQuery("prod", "SELECT * FROM users WHERE email = 'jane@x.com'");
    await expect(api.executeQuery("prod", "DELETE FROM users")).rejects.toBeTruthy();
    const h = await api.listHistory();
    expect(h.map((e) => [e.connectionId, e.outcome, e.runs])).toEqual([["prod", "blocked", 1], ["prod", "ok", 1], ["dev", "ok", 2]]);
    expect(h[1]).toMatchObject({ masked: true, sql: "SELECT * FROM users WHERE email = $1" });
    expect(await api.listHistory({ search: "users", connectionId: "prod", before: h[0].id })).toHaveLength(1);
    await api.clearHistory();
    expect(await api.listHistory()).toEqual([]);
  });

  it("audits production unlocks and writes", async () => {
    const api = createMockApi();
    await api.connect("prod");
    await api.unlockWrites("prod", 5, "INC-1", "app_prod");
    await api.executeQuery("prod", "UPDATE users SET a = 1 WHERE id = 2", undefined, "app_prod");
    await api.lockWrites("prod");
    expect((await api.readAuditLog()).map((l) => l.event)).toEqual(["lock", "write-result", "write", "unlock"]);
  });

  it("masks literals and comments", () => {
    expect(mockMask("select 'a''b', 42 -- jane\n from t /* x */")).toBe("select $1, $2 from t");
  });
});
