// Formatting for the history and audit lists. Times are shown in the local time zone.
import type { AuditRecord, HistoryEntry } from "../../api";

const pad = (n: number) => String(n).padStart(2, "0");
const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/** "14:05" today, "Oct 23 14:05" earlier this year, "2025-10-23 14:05" before that. */
export function formatWhen(iso: string, now = new Date()): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  const time = `${pad(d.getHours())}:${pad(d.getMinutes())}`;
  if (d.toDateString() === now.toDateString()) return time;
  if (d.getFullYear() === now.getFullYear()) return `${MONTHS[d.getMonth()]} ${d.getDate()} ${time}`;
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${time}`;
}

/** Short right-hand status of a history entry: duration, or what stopped it. */
export function entryStatus(e: HistoryEntry): string {
  if (e.outcome === "blocked") return "BLOCKED";
  if (e.outcome === "cancelled") return "CANCELLED";
  if (e.outcome === "error") return e.sqlstate ? `ERROR ${e.sqlstate}` : "ERROR";
  return e.durationMs === null ? "" : e.durationMs >= 1000 ? `${(e.durationMs / 1000).toFixed(1)} s` : `${e.durationMs} ms`;
}

export const auditIcon: Record<AuditRecord["event"], string> = {
  unlock: "lock_open",
  lock: "lock",
  expired: "timer_off",
  write: "edit",
  "write-result": "task_alt",
  "ai-access": "smart_toy",
  "ai-provider": "cloud_sync",
  "ai-provider-confirmed": "verified_user",
};
