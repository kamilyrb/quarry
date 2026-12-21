import { describe, expect, it } from "vitest";
import { createMockApi } from "../../api/mock";
import { ago } from "./activity";

describe("AI activity", () => {
  it("says how long ago, and nothing for old activity", () => {
    const now = Date.parse("2026-12-21T12:00:00Z");
    expect(ago("2026-12-21T11:59:40Z", now)).toBe("just now");
    expect(ago("2026-12-21T11:57:00Z", now)).toBe("3 min ago");
    expect(ago("2026-12-21T09:30:00Z", now)).toBe("2 h ago");
    expect(ago("2026-12-19T09:30:00Z", now)).toBeNull();
    expect(ago("nonsense", now)).toBeNull();
  });

  it("lists a connection only while the Ask panel answers about it", async () => {
    const ws = { groups: [{ id: "g", name: "G", icon: "folder", parent: null }], connections: [
      { id: "c", name: "c", group: "g", engine: "postgres", env: "dev", host: "h", port: 5432, database: "d", user: "u", readOnly: false, aiAccess: "schema" },
    ] } as unknown as Parameters<typeof createMockApi>[0];
    const api = createMockApi(ws);
    expect(await api.getAiActivity()).toEqual([]);
    let during: unknown;
    let asked = false;
    await api.ask({ id: "r", connectionId: "c", action: "explain", text: "SELECT 1", error: null, confirmation: null }, () => {
      if (!asked) { asked = true; during = api.getAiActivity(); }
    });
    expect(await during).toEqual([{ connectionId: "c", asking: true, lastMcp: null }]);
    expect(await api.getAiActivity()).toEqual([]);
  });
});
