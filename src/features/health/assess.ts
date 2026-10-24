// Turns raw health statistics into green / yellow / red findings (ADR-0021). Pure and tested; the
// thresholds live here so the UI and the tests agree.
import type { DatabaseHealth, TableHealth, XminHolder } from "../../api";

export type Level = "ok" | "info" | "warn" | "crit";
export const LEVELS: Level[] = ["ok", "info", "warn", "crit"];
export const worst = (levels: Level[]): Level => levels.reduce<Level>((a, b) => (LEVELS.indexOf(b) > LEVELS.indexOf(a) ? b : a), "ok");

/** Transaction IDs (and multixact IDs) wrap at 2^31; PostgreSQL stops accepting writes just before. */
export const WRAP_LIMIT = 2 ** 31;

export interface Finding {
  level: Level;
  /** i18n key under `health.finding.*`. */
  key: string;
  vars?: Record<string, string | number>;
}

export function wraparound(age: number, freezeMaxAge: number): Level {
  const share = age / WRAP_LIMIT;
  if (share >= 0.75) return "crit";
  if (share >= 0.5) return "warn";
  // Past autovacuum_freeze_max_age an anti-wraparound vacuum is due: normal, but worth showing.
  return age >= freezeMaxAge ? "info" : "ok";
}

export const percent = (age: number) => Math.round((age / WRAP_LIMIT) * 1000) / 10;

export function databaseFindings(db: DatabaseHealth): Finding[] {
  const out: Finding[] = [];
  const xid = wraparound(db.xidAge, db.freezeMaxAge);
  if (xid !== "ok") out.push({ level: xid, key: "wraparound", vars: { percent: percent(db.xidAge) } });
  const mxid = wraparound(db.mxidAge, db.multixactFreezeMaxAge);
  if (mxid !== "ok") out.push({ level: mxid, key: "multixact", vars: { percent: percent(db.mxidAge) } });
  if (!db.autovacuum) out.push({ level: "crit", key: "autovacuumOff" });
  return out;
}

const DEAD_MIN = 1_000;

export function tableFindings(t: TableHealth): Finding[] {
  const out: Finding[] = [];
  const xid = wraparound(t.xidAge, Infinity);
  if (xid !== "ok") out.push({ level: xid, key: "wraparound", vars: { percent: percent(t.xidAge) } });
  const mxid = wraparound(t.mxidAge, Infinity);
  if (mxid !== "ok") out.push({ level: mxid, key: "multixact", vars: { percent: percent(t.mxidAge) } });
  const rows = t.liveRows + t.deadRows;
  if (!t.autovacuumEnabled && rows > 0) out.push({ level: "warn", key: "autovacuumDisabled" });
  const ratio = rows ? t.deadRows / rows : 0;
  if (t.deadRows >= DEAD_MIN && ratio >= 0.5) {
    out.push({ level: "crit", key: "dead", vars: { percent: Math.round(ratio * 100) } });
  } else if (t.deadRows >= DEAD_MIN && (ratio >= 0.2 || t.deadRows >= 2 * Math.max(t.vacuumThreshold, 1))) {
    // Twice the trigger point: autovacuum is not keeping up with this table.
    out.push({ level: "warn", key: "dead", vars: { percent: Math.round(ratio * 100) } });
  }
  // Small tables never reach the autoanalyze trigger (50 changed rows by default): that is normal.
  const changed = Math.max(t.liveRows, t.modifiedSinceAnalyze);
  if (t.lastAnalyze === null && t.lastAutoanalyze === null && changed >= Math.max(t.analyzeThreshold, DEAD_MIN)) {
    out.push({ level: "warn", key: "neverAnalyzed" });
  } else if (t.modifiedSinceAnalyze >= DEAD_MIN && t.modifiedSinceAnalyze >= 2 * Math.max(t.analyzeThreshold, 1)) {
    out.push({ level: "warn", key: "staleStats" });
  }
  return out;
}

/**
 * Open transactions, prepared transactions and slots hold back cleanup for every table. Graded by
 * how long they have been open and by how old their XID is, whichever is worse: a stalled slot has
 * no start time but can bring the database to the wraparound limit.
 */
export function holderLevel(h: XminHolder, now: number, freezeMaxAge: number): Level {
  let byTime: Level = "info";
  if (h.kind === "slot" && h.state === "inactive") byTime = "warn";
  else if (h.kind === "prepared") byTime = "warn";
  else {
    const minutes = h.since ? (now - h.since) / 60 : 0;
    if (h.kind === "session" && minutes >= 60 && h.state !== "walsender") byTime = "crit";
    else if (minutes >= 10 || h.state === "idle in transaction") byTime = "warn";
  }
  const byAge = wraparound(h.age, freezeMaxAge);
  return worst([byTime, byAge === "info" ? "warn" : byAge]);
}

/** Latest of the manual and automatic run, or null. */
export const latest = (a: number | null, b: number | null) => (a === null ? b : b === null ? a : Math.max(a, b));

export function ago(seconds: number | null, now: number): string {
  if (seconds === null) return "never";
  const s = Math.max(0, now - seconds);
  if (s < 90) return "just now";
  if (s < 90 * 60) return `${Math.round(s / 60)} min ago`;
  if (s < 36 * 3600) return `${Math.round(s / 3600)} h ago`;
  return `${Math.round(s / 86400)} d ago`;
}

export function duration(seconds: number | null): string {
  if (seconds === null) return "-";
  if (seconds < 90) return `${Math.round(seconds)} s`;
  if (seconds < 90 * 60) return `${Math.round(seconds / 60)} min`;
  return `${(seconds / 3600).toFixed(1)} h`;
}

export function bytes(n: number): string {
  const units = ["B", "kB", "MB", "GB", "TB"];
  let i = 0;
  while (n >= 1024 && i < units.length - 1) { n /= 1024; i++; }
  return `${n >= 10 || i === 0 ? Math.round(n) : n.toFixed(1)} ${units[i]}`;
}
