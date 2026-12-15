// Command palette entries and ranking (ADR-0023). Pure: the palette builds the entries from the store
// and ranks them here. No entry runs SQL; the closest one types it into a console.
import type { Capability, Connection, Environment, Relation, SavedQuery, SchemaTree } from "../../api";
import type { Loadable } from "../../state/store";

export type ItemKind = "action" | "connection" | "table" | "schema" | "saved" | "health";

export interface Item {
  id: string;
  kind: ItemKind;
  label: string;
  /** Searched too, shown dimmed. */
  detail?: string;
  icon: string;
  /** Environment of the connection the entry acts on, shown as a tag. */
  env?: Environment;
  run(): void;
}

/** Higher is better; null when `query` is not a subsequence of `text`. Case-insensitive. */
export function score(query: string, text: string): number | null {
  const q = query.toLowerCase(), s = text.toLowerCase();
  if (!q) return 0;
  const at = s.indexOf(q);
  if (at === 0) return 1000 - s.length;
  if (at > 0) {
    // A match at a word start ("orders" in "public.orders") beats one inside a word.
    const boundary = /[\s._\-/:(]/.test(s[at - 1]);
    return (boundary ? 800 : 600) - at - s.length / 100;
  }
  let pos = 0, gaps = 0, last = -1;
  for (const ch of q) {
    const i = s.indexOf(ch, pos);
    if (i < 0) return null;
    if (last >= 0) gaps += i - last - 1;
    last = i;
    pos = i + 1;
  }
  return 300 - gaps - s.length / 100;
}

const KIND_ORDER: ItemKind[] = ["action", "connection", "saved", "table", "schema", "health"];

export function rank(items: Item[], query: string, limit = 50): Item[] {
  const q = query.trim();
  const scored = items
    .map((item) => {
      // The detail (group, host, folder) only counts as a plain substring: scattered letters over a
      // long detail would match almost anything.
      const inDetail = q && item.detail?.toLowerCase().includes(q.toLowerCase()) ? 200 : -Infinity;
      const best = Math.max(score(q, item.label) ?? -Infinity, inDetail);
      return { item, best };
    })
    .filter((x) => x.best > -Infinity);
  scored.sort((a, b) => b.best - a.best || KIND_ORDER.indexOf(a.item.kind) - KIND_ORDER.indexOf(b.item.kind));
  return scored.slice(0, limit).map((x) => x.item);
}

export interface Sources {
  connections: Connection[];
  groupPath(groupId: string): string;
  schemas: Record<string, Loadable<SchemaTree>>;
  saved: SavedQuery[];
  activeConnectionId: string | null;
  /** Whether the connection's engine has an optional feature (ADR-0032); absent: all of them. */
  supports?(c: Connection, capability: Capability): boolean;
}

export interface Actions {
  openConsole(connectionId: string, sql?: string): void;
  openStructure(connectionId: string, r: Relation): void;
  openDiagram(connectionId: string, schema: string): void;
  openHealth(connectionId: string): void;
  openSaved(id: string): void;
  general: { id: string; label: string; icon: string; run(): void }[];
}

export function buildItems(src: Sources, act: Actions): Item[] {
  const items: Item[] = act.general.map((g) => ({ id: `a:${g.id}`, kind: "action", label: g.label, icon: g.icon, run: g.run }));
  for (const c of src.connections) {
    items.push({ id: `c:${c.id}`, kind: "connection", label: c.name, detail: `${src.groupPath(c.group)} ${c.host} ${c.database}`,
      icon: "terminal", env: c.env, run: () => act.openConsole(c.id) });
    const can = (capability: Capability) => src.supports?.(c, capability) ?? true;
    if (can("health")) items.push({ id: `h:${c.id}`, kind: "health", label: `Health: ${c.name}`, detail: c.database, icon: "monitor_heart", env: c.env,
      run: () => act.openHealth(c.id) });
    const tree = src.schemas[c.id];
    if (tree?.status !== "ready") continue;
    for (const s of can("diagram") ? tree.data.schemas : []) {
      items.push({ id: `s:${c.id}:${s}`, kind: "schema", label: `ER diagram: ${s}`, detail: c.name, icon: "account_tree", env: c.env,
        run: () => act.openDiagram(c.id, s) });
    }
    for (const r of can("structure") ? tree.data.relations : []) {
      items.push({ id: `t:${c.id}:${r.oid}`, kind: "table", label: `${r.schema}.${r.name}`, detail: c.name,
        icon: r.kind === "view" || r.kind === "materialized-view" ? "visibility" : r.kind === "sequence" ? "format_list_numbered" : "table",
        env: c.env, run: () => act.openStructure(c.id, r) });
    }
  }
  for (const q of src.saved) {
    items.push({ id: `q:${q.id}`, kind: "saved", label: q.name, detail: q.folder || undefined, icon: "bookmark", run: () => act.openSaved(q.id) });
  }
  return items;
}
