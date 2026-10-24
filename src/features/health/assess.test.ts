import { describe, expect, it } from "vitest";
import type { DatabaseHealth, TableHealth } from "../../api";
import { ago, bytes, databaseFindings, holderLevel, tableFindings, worst, wraparound, WRAP_LIMIT } from "./assess";

const table = (extra: Partial<TableHealth> = {}): TableHealth => ({
  oid: 1, schema: "public", name: "t", estimatedRows: 10_000, estimatedBytes: 0, liveRows: 10_000, deadRows: 100,
  modifiedSinceAnalyze: 100, lastVacuum: null, lastAutovacuum: 1, lastAnalyze: null, lastAutoanalyze: 1,
  vacuumCount: 0, autovacuumCount: 1, analyzeCount: 0, autoanalyzeCount: 1, xidAge: 1000, mxidAge: 10,
  vacuumThreshold: 2050, analyzeThreshold: 1050, autovacuumEnabled: true, ...extra,
});
const keys = (t: TableHealth) => tableFindings(t).map((f) => `${f.level}:${f.key}`);

describe("health assessment", () => {
  it("grades wraparound by the share of the 2^31 limit", () => {
    expect(wraparound(150_000_000, 200_000_000)).toBe("ok");
    expect(wraparound(210_000_000, 200_000_000)).toBe("info");
    expect(wraparound(WRAP_LIMIT * 0.5, 200_000_000)).toBe("warn");
    expect(wraparound(WRAP_LIMIT * 0.8, 200_000_000)).toBe("crit");
  });

  it("flags the database when autovacuum is off", () => {
    const db: DatabaseHealth = { name: "app", xidAge: 1, mxidAge: 1, freezeMaxAge: 200_000_000, multixactFreezeMaxAge: 400_000_000,
      autovacuum: false, inRecovery: false, serverStarted: null, statsReset: null, fullVisibility: true };
    expect(databaseFindings(db)).toEqual([{ level: "crit", key: "autovacuumOff" }]);
  });

  it("is quiet for a healthy table", () => {
    expect(keys(table())).toEqual([]);
  });

  it("grades dead rows by ratio and by how far past the autovacuum trigger they are", () => {
    expect(keys(table({ deadRows: 3000 }))).toEqual(["warn:dead"]); // 23 %
    expect(keys(table({ deadRows: 12_000 }))).toEqual(["crit:dead"]); // 55 %
    expect(keys(table({ liveRows: 1_000_000, deadRows: 50_000, vacuumThreshold: 20_050 }))).toEqual(["warn:dead"]); // 2.5x trigger
    expect(keys(table({ liveRows: 100, deadRows: 900 }))).toEqual([]); // too small to matter
  });

  it("notices missing and stale statistics and disabled autovacuum", () => {
    expect(keys(table({ lastAutoanalyze: null }))).toEqual(["warn:neverAnalyzed"]);
    // A handful of rows never triggers autoanalyze; that is not a problem.
    expect(keys(table({ lastAutoanalyze: null, liveRows: 12, deadRows: 7, modifiedSinceAnalyze: 12, analyzeThreshold: 51 }))).toEqual([]);
    expect(keys(table({ modifiedSinceAnalyze: 5000 }))).toEqual(["warn:staleStats"]);
    expect(keys(table({ autovacuumEnabled: false }))).toEqual(["warn:autovacuumDisabled"]);
    expect(keys(table({ xidAge: WRAP_LIMIT * 0.6 }))).toEqual(["warn:wraparound"]);
    expect(worst(tableFindings(table({ xidAge: WRAP_LIMIT * 0.8, deadRows: 3000 })).map((f) => f.level))).toBe("crit");
  });

  it("grades what holds back the xmin horizon", () => {
    const now = 10_000;
    const session = { kind: "session" as const, id: "1", age: 5, state: "active", user: null, application: null, since: now - 60 };
    const freeze = 200_000_000;
    expect(holderLevel(session, now, freeze)).toBe("info");
    expect(holderLevel({ ...session, state: "idle in transaction" }, now, freeze)).toBe("warn");
    expect(holderLevel({ ...session, since: now - 7200 }, now, freeze)).toBe("crit");
    expect(holderLevel({ ...session, kind: "slot", state: "inactive", since: null }, now, freeze)).toBe("warn");
    // A stalled active slot has no start time; its XID age decides.
    const slot = { ...session, kind: "slot" as const, state: "active", since: null };
    expect(holderLevel({ ...slot, age: 250_000_000 }, now, freeze)).toBe("warn");
    expect(holderLevel({ ...slot, age: WRAP_LIMIT * 0.7 }, now, freeze)).toBe("warn");
    expect(holderLevel({ ...slot, age: WRAP_LIMIT * 0.8 }, now, freeze)).toBe("crit");
    expect(holderLevel({ ...session, kind: "prepared", age: WRAP_LIMIT * 0.8 }, now, freeze)).toBe("crit");
  });

  it("formats times and sizes", () => {
    expect(ago(null, 100)).toBe("never");
    expect(ago(0, 7200)).toBe("2 h ago");
    expect(ago(0, 3 * 86400)).toBe("3 d ago");
    expect(bytes(1536)).toBe("1.5 kB");
    expect(bytes(50 * 1024 ** 3)).toBe("50 GB");
  });
});
