// Frontend copy of the connection-change rules in src-tauri/src/domain.rs (ADR-0011). The backend
// enforces them; the UI uses them to ask for the typed confirmation before saving.
import type { Connection, Environment, Group } from "../api/types";

export const opensReadOnly = (c: Pick<Connection, "env" | "readOnly">) => c.env === "prod" || c.readOnly;

export type ProtectedChange = "leaves-prod" | "read-only-off" | "name" | "host" | "port" | "user" | "database" | "ca-cert";

/** What saving `to` over `from` changes that needs a typed confirmation (empty = save freely). */
export function protectedChanges(from: Connection, to: Connection): ProtectedChange[] {
  const out: ProtectedChange[] = [];
  if (from.env === "prod" && to.env !== "prod") out.push("leaves-prod");
  if (opensReadOnly(from) && !opensReadOnly(to)) out.push("read-only-off");
  if (from.env === "prod" || opensReadOnly(from)) {
    for (const k of ["name", "host", "port", "user", "database"] as const) if (from[k] !== to[k]) out.push(k);
    // A different trusted CA decides who may receive the password (ADR-0029).
    if ((from.caCert ?? null) !== (to.caCert ?? null)) out.push("ca-cert");
  }
  return out;
}

/** ADR-0004: host names that look like production suggest the `prod` environment. */
export function suggestedEnv(host: string): Environment | null {
  return /prod|prd|live/i.test(host) ? "prod" : null;
}

/** Groups `id` may move under: everything except itself and its descendants. */
export function allowedParents(groups: Group[], id: string | null): Group[] {
  if (!id) return groups;
  const banned = new Set([id]);
  let grew = true;
  while (grew) {
    grew = false;
    for (const g of groups) if (g.parent && banned.has(g.parent) && !banned.has(g.id)) { banned.add(g.id); grew = true; }
  }
  return groups.filter((g) => !banned.has(g.id));
}

/** Groups in tree order with their depth, for indented pickers. */
export function groupTree(groups: Group[]): { group: Group; depth: number }[] {
  const out: { group: Group; depth: number }[] = [];
  const walk = (parent: string | null, depth: number) =>
    groups.filter((g) => g.parent === parent).forEach((g) => { out.push({ group: g, depth }); walk(g.id, depth + 1); });
  walk(null, 0);
  return out;
}
