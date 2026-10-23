// Frontend view of ADR-0004. The backend enforces read-only; this only decides what the UI shows.
import type { Connection, Environment, Group } from "../api/types";

/** Connection id -> epoch ms until which writes are unlocked. */
export type Unlocks = Record<string, number>;

export const envColor = (env: Environment) => `var(--env-${env})`;

export function isUnlocked(c: Connection, unlocks: Unlocks, now = Date.now()): boolean {
  return c.env === "prod" && (unlocks[c.id] ?? 0) > now;
}

export function isReadOnly(c: Connection, unlocks: Unlocks, now = Date.now()): boolean {
  if (c.env === "prod") return !isUnlocked(c, unlocks, now);
  return c.readOnly;
}

/** "SOCRadar Platform / EU Region" - shown everywhere so two `prod`s in different groups never look alike (ADR-0007). */
export function groupPath(groups: Group[], id: string): string {
  const names: string[] = [];
  const seen = new Set<string>();
  for (let g = groups.find((x) => x.id === id); g && !seen.has(g.id); g = groups.find((x) => x.id === g!.parent)) {
    seen.add(g.id);
    names.unshift(g.name);
  }
  return names.join(" / ");
}

/** SSH host inherited from the nearest group that defines one. */
export function inheritedSsh(groups: Group[], id: string): string | null {
  for (let g = groups.find((x) => x.id === id); g; g = groups.find((x) => x.id === g!.parent)) {
    if (g.sshHost) return g.sshHost;
  }
  return null;
}

/** All connections in a group, including nested subgroups. */
export function connectionsInGroup(groups: Group[], conns: Connection[], id: string): Connection[] {
  const ids = new Set([id]);
  let grew = true;
  while (grew) {
    grew = false;
    for (const g of groups) if (g.parent && ids.has(g.parent) && !ids.has(g.id)) { ids.add(g.id); grew = true; }
  }
  return conns.filter((c) => ids.has(c.group));
}
