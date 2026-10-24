import { describe, expect, it } from "vitest";
import type { HistoryEntry } from "../../api";
import { entryStatus, formatWhen } from "./format";

const now = new Date(2026, 9, 24, 15, 0);

describe("history formatting", () => {
  it("shows the time today and the date before", () => {
    expect(formatWhen(new Date(2026, 9, 24, 9, 5).toISOString(), now)).toBe("09:05");
    expect(formatWhen(new Date(2026, 9, 23, 23, 41).toISOString(), now)).toBe("Oct 23 23:41");
    expect(formatWhen(new Date(2025, 0, 2, 8, 0).toISOString(), now)).toBe("2025-01-02 08:00");
    expect(formatWhen("garbage", now)).toBe("garbage");
  });

  it("says what stopped a statement", () => {
    const e = { outcome: "ok", durationMs: 41, sqlstate: null } as HistoryEntry;
    expect(entryStatus(e)).toBe("41 ms");
    expect(entryStatus({ ...e, durationMs: 1200 })).toBe("1.2 s");
    expect(entryStatus({ ...e, outcome: "blocked" })).toBe("BLOCKED");
    expect(entryStatus({ ...e, outcome: "error", sqlstate: "42P01" })).toBe("ERROR 42P01");
  });
});
