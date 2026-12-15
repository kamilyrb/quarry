import { create } from "zustand";
import { api, type ApiError, type Capability, type Connection, type ColumnInfo, type Health, type SavedQuery, type SavedQueryInput, type RelationDetails, type SchemaGraph, type SessionMode, type Statement, type Environment, type QueryResult, type SchemaTree, type SessionInfo, type Workspace } from "../api";
import type { Unlocks } from "../safety/environment";
import type { EditState } from "../features/edit/model";

export type Rail = "explorer" | "saved" | "history" | "diagram" | "dashboards" | "insights" | "settings";
export type TreeMode = "groups" | "env";
export type Theme = "dark" | "light";

export type DialogState =
  | { kind: "group"; id: string | null; parent: string | null }
  | { kind: "connection"; id: string | null; group: string | null }
  | { kind: "unlock"; connectionId: string }
  /** Save a console's SQL (`id` updates that saved query). */
  | { kind: "save-query"; sql: string; connectionId: string | null; id: string | null; tabId?: string }
  | { kind: "open-saved"; id: string }
  | null;

export interface ConsoleTab {
  id: string;
  /** A SQL console, a relation's structure (ADR-0019), a schema's ER diagram (ADR-0020) or database health (ADR-0021). */
  kind?: "console" | "structure" | "diagram" | "health";
  relation?: { oid: number; schema: string; name: string };
  schema?: string;
  /** The saved query this console was opened from, so saving updates it. */
  savedId?: string;
  connectionId: string;
  title: string;
  sql: string;
  rowLimit: number;
}

export interface LogLine {
  at: string;
  level: "ok" | "err" | "info";
  text: string;
}

/** Last run of a console tab. `mark` is a UTF-16 range in the editor to highlight. */
export interface RunState {
  /**
   * What `result` came from (saved together with it), so "fetch more" re-runs exactly that statement.
   * `mode` is the session mode it ran in: only read-only runs passed the backend's volatile check.
   */
  last: { text: string; range: { from: number; to: number }; statement: Statement; mode: SessionMode } | null;
  /** Index of the first row of `result` (pages after the first, ADR-0027). */
  offset?: number;
  running: boolean;
  result: QueryResult | null;
  error: ApiError | null;
  /** The statement `error` is about, for "Fix error" in the Ask panel. */
  errorText?: string;
  blocked: { kind: string } | null;
  mark: { from: number; to: number } | null;
  log: LogLine[];
}

export type Loadable<T> = { status: "loading" } | { status: "ready"; data: T } | { status: "error"; error: ApiError };

/** Health is fetched again on refresh; the last result stays visible meanwhile. `at`: fetch time (ms). */
export type HealthState = Loadable<Health> & { at?: number; refreshing?: boolean };

export const emptyRun: RunState = { last: null, running: false, result: null, error: null, blocked: null, mark: null, log: [] };

export interface Snack {
  icon: string;
  text: string;
  /** Lets the same message show again. */
  seq: number;
}

interface AppState {
  workspace: Workspace;
  loaded: boolean;
  activeConnectionId: string | null;
  rail: Rail;
  treeMode: TreeMode;
  envFilter: Environment | "all";
  expanded: Record<string, boolean>;
  theme: Theme;
  unlocks: Unlocks;
  dialog: DialogState;
  snack: Snack | null;
  tabs: ConsoleTab[];
  activeTabId: string | null;
  /** Optional features per engine, from the backend (ADR-0032). Empty until loaded: nothing optional shows. */
  engines: Record<string, Capability[]>;
  /** Open backend sessions, as last reported by the backend. */
  sessions: Record<string, SessionInfo>;
  runs: Record<string, RunState>;
  /** Pending grid edits per console tab (ADR-0026). */
  edits: Record<string, EditState>;
  schemas: Record<string, Loadable<SchemaTree>>;
  /** Keyed by `${connectionId}:${relationOid}`. */
  columns: Record<string, Loadable<ColumnInfo[]>>;
  /** Keyed by `${connectionId}:${relationOid}`. */
  details: Record<string, Loadable<RelationDetails>>;
  /** Keyed by `${connectionId}:${schema}`. */
  graphs: Record<string, Loadable<SchemaGraph>>;
  /** Keyed by connection id. */
  health: Record<string, HealthState>;
  saved: Loadable<SavedQuery[]> | null;
  paletteOpen: boolean;

  load(): Promise<void>;
  setWorkspace(ws: Workspace): void;
  /** Drops everything the UI holds for a deleted connection (tabs, session, schema, unlock). */
  forgetConnection(connectionId: string): void;
  openDialog(d: DialogState): void;
  closeDialog(): void;
  showSnack(icon: string, text: string): void;
  clearSnack(): void;
  /** Opens every group above `groupId`, so a new connection is visible. */
  revealGroup(groupId: string): void;
  /** Focuses the connection's console tab, opening one if it has none. With `sql`, always a new tab holding it. */
  openConsole(connectionId: string, opts?: { forceNew?: boolean; sql?: string; savedId?: string; title?: string }): void;
  loadSaved(): Promise<void>;
  setPalette(open: boolean): void;
  /** Saves and reloads the list; rejects with the backend's error. */
  saveQuery(input: SavedQueryInput): Promise<SavedQuery>;
  deleteSaved(id: string): Promise<void>;
  /** Focuses the relation's structure tab, opening one if needed. */
  openStructure(connectionId: string, relation: { oid: number; schema: string; name: string }): void;
  loadDetails(connectionId: string, relation: number, force?: boolean): Promise<void>;
  /** Focuses the schema's diagram tab, opening one if needed. */
  openDiagram(connectionId: string, schema: string): void;
  loadGraph(connectionId: string, schema: string, force?: boolean): Promise<void>;
  /** Focuses the connection's health tab, opening one if needed. */
  openHealth(connectionId: string): void;
  /**
   * Always fetches again (statistics change); a fetch already in flight is not repeated. `background`
   * (auto refresh) never opens or reopens a connection: without a session it does nothing.
   */
  loadHealth(connectionId: string, opts?: { background?: boolean }): Promise<void>;
  activateTab(id: string): void;
  closeTab(id: string): void;
  setTabSql(id: string, sql: string): void;
  setTabLimit(id: string, rowLimit: number): void;
  setSession(connectionId: string, info: SessionInfo | null): void;
  updateRun(tabId: string, patch: Partial<RunState>, log?: Omit<LogLine, "at">): void;
  setEdits(tabId: string, edits: EditState | null): void;
  /** The open session, connecting first if needed (`fresh` reconnects). */
  ensureSession(connectionId: string, fresh?: boolean): Promise<SessionInfo>;
  /** Runs `call` with an open session; reconnects once if the backend closed it (nothing ran then). */
  withSession<T>(connectionId: string, call: () => Promise<T>): Promise<T>;
  loadSchema(connectionId: string, force?: boolean): Promise<void>;
  loadColumns(connectionId: string, relation: number): Promise<void>;
  selectConnection(id: string): void;
  setRail(rail: Rail): void;
  setTreeMode(mode: TreeMode): void;
  setEnvFilter(env: Environment | "all"): void;
  toggleExpanded(key: string): void;
  toggleTheme(): void;
  /** Ends a write unlock (backend first; the UI follows what it reports). */
  lock(id: string): Promise<void>;
  unlock(id: string, minutes: number, reason: string, confirmation: string): Promise<void>;
}

/** Whether the connection's engine has an optional feature (ADR-0032). Features are hidden by this, never by engine name. */
export const supports = (engines: AppState["engines"], c: Pick<Connection, "engine"> | undefined, capability: Capability) =>
  !!c && (engines[c.engine ?? "postgres"] ?? []).includes(capability);

export const useSupports = (connectionId: string, capability: Capability) =>
  useApp((s) => supports(s.engines, s.workspace.connections.find((c) => c.id === connectionId), capability));

export const useApp = create<AppState>((set, get) => ({
  workspace: { groups: [], connections: [] },
  loaded: false,
  activeConnectionId: null,
  rail: "explorer",
  treeMode: "groups",
  envFilter: "all",
  expanded: {},
  theme: "dark",
  unlocks: {},
  dialog: null,
  snack: null,
  tabs: [],
  activeTabId: null,
  engines: {},
  sessions: {},
  runs: {},
  edits: {},
  schemas: {},
  columns: {},
  details: {},
  graphs: {},
  health: {},
  saved: null,
  paletteOpen: false,

  async load() {
    const [workspace, engines] = await Promise.all([api.getWorkspace(), api.listEngines()]);
    const expanded = Object.fromEntries(workspace.groups.map((g) => [`g:${g.id}`, true]));
    set({ workspace, loaded: true, expanded, engines: Object.fromEntries(engines.map((e) => [e.engine, e.capabilities])) });
  },
  setWorkspace: (workspace) => set({ workspace }),
  forgetConnection: (connectionId) => {
    const s = get();
    const drop = <T,>(m: Record<string, T>) => Object.fromEntries(Object.entries(m).filter(([k]) => k !== connectionId));
    const tabs = s.tabs.filter((t) => t.connectionId !== connectionId);
    const goneTabs = new Set(s.tabs.filter((t) => t.connectionId === connectionId).map((t) => t.id));
    const active = tabs.find((t) => t.id === s.activeTabId) ?? tabs[tabs.length - 1] ?? null;
    set({
      tabs,
      runs: Object.fromEntries(Object.entries(s.runs).filter(([k]) => !goneTabs.has(k))),
      edits: Object.fromEntries(Object.entries(s.edits).filter(([k]) => !goneTabs.has(k))),
      activeTabId: active?.id ?? null,
      activeConnectionId: s.activeConnectionId === connectionId ? active?.connectionId ?? null : s.activeConnectionId,
      sessions: drop(s.sessions),
      schemas: drop(s.schemas),
      unlocks: drop(s.unlocks),
      columns: Object.fromEntries(Object.entries(s.columns).filter(([k]) => !k.startsWith(`${connectionId}:`))),
      details: Object.fromEntries(Object.entries(s.details).filter(([k]) => !k.startsWith(`${connectionId}:`))),
      graphs: Object.fromEntries(Object.entries(s.graphs).filter(([k]) => !k.startsWith(`${connectionId}:`))),
      health: drop(s.health),
    });
  },
  openDialog: (dialog) => set({ dialog }),
  closeDialog: () => set({ dialog: null }),
  showSnack: (icon, text) => set({ snack: { icon, text, seq: (get().snack?.seq ?? 0) + 1 } }),
  clearSnack: () => set({ snack: null }),
  revealGroup: (groupId) => {
    const expanded = { ...get().expanded };
    const groups = get().workspace.groups;
    for (let g = groups.find((x) => x.id === groupId); g; g = groups.find((x) => x.id === g!.parent)) {
      expanded[`g:${g.id}`] = true;
    }
    set({ expanded });
  },
  selectConnection: (id) => get().openConsole(id),
  openConsole: (connectionId, opts) => {
    const existing = opts?.forceNew || opts?.sql !== undefined ? undefined
      : get().tabs.find((t) => t.connectionId === connectionId && (t.kind ?? "console") === "console");
    if (existing) {
      set({ activeTabId: existing.id, activeConnectionId: connectionId });
      return;
    }
    const n = get().tabs.filter((t) => t.connectionId === connectionId && (t.kind ?? "console") === "console").length;
    const tab: ConsoleTab = { id: crypto.randomUUID(), connectionId, title: opts?.title ?? (n ? `console ${n + 1}` : "console"),
      sql: opts?.sql ?? "", rowLimit: 1000, savedId: opts?.savedId };
    set({ tabs: [...get().tabs, tab], activeTabId: tab.id, activeConnectionId: connectionId });
  },
  setPalette: (paletteOpen) => set({ paletteOpen }),
  loadSaved: async () => {
    if (get().saved?.status === "loading") return;
    if (!get().saved) set({ saved: { status: "loading" } });
    try {
      set({ saved: { status: "ready", data: await api.listSavedQueries() } });
    } catch (e) {
      set({ saved: { status: "error", error: e as ApiError } });
    }
  },
  saveQuery: async (input) => {
    const q = await api.saveQuery(input);
    await get().loadSaved();
    return q;
  },
  deleteSaved: async (id) => {
    await api.deleteSavedQuery(id);
    set({ tabs: get().tabs.map((t) => (t.savedId === id ? { ...t, savedId: undefined } : t)) });
    await get().loadSaved();
  },
  openStructure: (connectionId, relation) => {
    const existing = get().tabs.find((t) => t.kind === "structure" && t.connectionId === connectionId && t.relation?.oid === relation.oid);
    if (existing) {
      set({ activeTabId: existing.id, activeConnectionId: connectionId });
      return;
    }
    const tab: ConsoleTab = { id: crypto.randomUUID(), kind: "structure", relation, connectionId, title: relation.name, sql: "", rowLimit: 1000 };
    set({ tabs: [...get().tabs, tab], activeTabId: tab.id, activeConnectionId: connectionId });
  },
  loadDetails: async (connectionId, relation, force) => {
    const key = `${connectionId}:${relation}`;
    const prev = get().details[key];
    if (prev && (prev.status === "loading" || (prev.status === "ready" && !force))) return;
    set({ details: { ...get().details, [key]: { status: "loading" } } });
    let next: Loadable<RelationDetails>;
    try {
      next = { status: "ready", data: await get().withSession(connectionId, () => api.describeRelation(connectionId, relation)) };
    } catch (e) {
      next = { status: "error", error: e as ApiError };
    }
    if (!get().workspace.connections.some((c) => c.id === connectionId)) return;
    set({ details: { ...get().details, [key]: next } });
  },
  openDiagram: (connectionId, schema) => {
    const existing = get().tabs.find((t) => t.kind === "diagram" && t.connectionId === connectionId && t.schema === schema);
    if (existing) {
      set({ activeTabId: existing.id, activeConnectionId: connectionId });
      return;
    }
    const tab: ConsoleTab = { id: crypto.randomUUID(), kind: "diagram", schema, connectionId, title: schema, sql: "", rowLimit: 1000 };
    set({ tabs: [...get().tabs, tab], activeTabId: tab.id, activeConnectionId: connectionId });
  },
  loadGraph: async (connectionId, schema, force) => {
    const key = `${connectionId}:${schema}`;
    const prev = get().graphs[key];
    if (prev && (prev.status === "loading" || (prev.status === "ready" && !force))) return;
    set({ graphs: { ...get().graphs, [key]: { status: "loading" } } });
    let next: Loadable<SchemaGraph>;
    try {
      next = { status: "ready", data: await get().withSession(connectionId, () => api.schemaGraph(connectionId, schema)) };
    } catch (e) {
      next = { status: "error", error: e as ApiError };
    }
    if (!get().workspace.connections.some((c) => c.id === connectionId)) return;
    set({ graphs: { ...get().graphs, [key]: next } });
  },
  openHealth: (connectionId) => {
    const existing = get().tabs.find((t) => t.kind === "health" && t.connectionId === connectionId);
    if (existing) {
      set({ activeTabId: existing.id, activeConnectionId: connectionId });
      return;
    }
    const tab: ConsoleTab = { id: crypto.randomUUID(), kind: "health", connectionId, title: "health", sql: "", rowLimit: 1000 };
    set({ tabs: [...get().tabs, tab], activeTabId: tab.id, activeConnectionId: connectionId });
  },
  loadHealth: async (connectionId, opts) => {
    const prev = get().health[connectionId];
    if (prev?.status === "loading" || prev?.refreshing) return;
    if (opts?.background && !get().sessions[connectionId]) return;
    // The last result stays visible while refreshing.
    set({ health: { ...get().health, [connectionId]: prev ? { ...prev, refreshing: true } : { status: "loading" } } });
    let next: HealthState;
    try {
      const call = () => api.databaseHealth(connectionId);
      next = { status: "ready", data: await (opts?.background ? call() : get().withSession(connectionId, call)), at: Date.now() };
    } catch (e) {
      const error = e as ApiError;
      if (error.code === "not_connected") get().setSession(connectionId, null);
      next = { status: "error", error };
    }
    if (!get().workspace.connections.some((c) => c.id === connectionId)) return;
    set({ health: { ...get().health, [connectionId]: next } });
  },
  activateTab: (id) => {
    const tab = get().tabs.find((t) => t.id === id);
    if (tab) set({ activeTabId: id, activeConnectionId: tab.connectionId });
  },
  closeTab: (id) => {
    const { tabs, activeTabId, runs } = get();
    const i = tabs.findIndex((t) => t.id === id);
    if (i < 0) return;
    const rest = tabs.filter((t) => t.id !== id);
    const { [id]: _, ...otherRuns } = runs;
    const { [id]: __, ...otherEdits } = get().edits;
    const next = activeTabId === id ? rest[Math.max(0, i - 1)] ?? null : rest.find((t) => t.id === activeTabId) ?? null;
    set({ tabs: rest, runs: otherRuns, edits: otherEdits, activeTabId: next?.id ?? null, activeConnectionId: next?.connectionId ?? get().activeConnectionId });
  },
  setTabSql: (id, sql) => set({ tabs: get().tabs.map((t) => (t.id === id ? { ...t, sql } : t)) }),
  setTabLimit: (id, rowLimit) => set({ tabs: get().tabs.map((t) => (t.id === id ? { ...t, rowLimit } : t)) }),
  setSession: (connectionId, info) => {
    const { [connectionId]: _, ...rest } = get().sessions;
    // Unlock state is whatever the backend last reported for this session.
    const { [connectionId]: __, ...otherUnlocks } = get().unlocks;
    const until = info?.unlockedUntil ? Date.parse(info.unlockedUntil) : null;
    set({
      sessions: info ? { ...rest, [connectionId]: info } : rest,
      unlocks: until ? { ...otherUnlocks, [connectionId]: until } : otherUnlocks,
    });
  },
  ensureSession: async (connectionId, fresh) => {
    const current = get().sessions[connectionId];
    if (current && !fresh) return current;
    const info = await api.connect(connectionId);
    get().setSession(connectionId, info);
    return info;
  },
  withSession: async (connectionId, call) => {
    await get().ensureSession(connectionId);
    try {
      return await call();
    } catch (e) {
      if ((e as ApiError).code !== "not_connected") throw e;
      await get().ensureSession(connectionId, true);
      return call();
    }
  },
  loadSchema: async (connectionId, force) => {
    const prev = get().schemas[connectionId];
    if (prev && (prev.status === "loading" || (prev.status === "ready" && !force))) return;
    set({ schemas: { ...get().schemas, [connectionId]: { status: "loading" } } });
    let next: Loadable<SchemaTree>;
    try {
      next = { status: "ready", data: await get().withSession(connectionId, () => api.listSchema(connectionId)) };
    } catch (e) {
      next = { status: "error", error: e as ApiError };
    }
    // The connection may have been deleted meanwhile.
    if (!get().workspace.connections.some((c) => c.id === connectionId)) return;
    // Columns and structure can be stale after a refresh too.
    const fresh = <T,>(m: Record<string, T>) => force ? Object.fromEntries(Object.entries(m).filter(([k]) => !k.startsWith(`${connectionId}:`))) : m;
    set({ schemas: { ...get().schemas, [connectionId]: next }, columns: fresh(get().columns), details: fresh(get().details), graphs: fresh(get().graphs) });
  },
  loadColumns: async (connectionId, relation) => {
    const key = `${connectionId}:${relation}`;
    const prev = get().columns[key];
    if (prev && prev.status !== "error") return;
    set({ columns: { ...get().columns, [key]: { status: "loading" } } });
    let next: Loadable<ColumnInfo[]>;
    try {
      next = { status: "ready", data: await get().withSession(connectionId, () => api.listColumns(connectionId, relation)) };
    } catch (e) {
      next = { status: "error", error: e as ApiError };
    }
    if (!get().workspace.connections.some((c) => c.id === connectionId)) return;
    set({ columns: { ...get().columns, [key]: next } });
  },
  setEdits: (tabId, e) => {
    const { [tabId]: _, ...rest } = get().edits;
    set({ edits: e ? { ...rest, [tabId]: e } : rest });
  },
  updateRun: (tabId, patch, line) => {
    const prev = get().runs[tabId] ?? emptyRun;
    const log = line ? [...prev.log, { ...line, at: new Date().toTimeString().slice(0, 8) }].slice(-200) : prev.log;
    set({ runs: { ...get().runs, [tabId]: { ...prev, ...patch, log } } });
  },
  setRail: (rail) => set({ rail }),
  setTreeMode: (treeMode) => set({ treeMode }),
  setEnvFilter: (envFilter) => set({ envFilter }),
  toggleExpanded: (key) => set({ expanded: { ...get().expanded, [key]: !get().expanded[key] } }),
  toggleTheme: () => {
    const theme = get().theme === "dark" ? "light" : "dark";
    document.documentElement.dataset.theme = theme;
    set({ theme });
  },
  lock: async (id) => {
    get().setSession(id, await api.lockWrites(id));
  },
  unlock: async (id, minutes, reason, confirmation) => {
    get().setSession(id, await api.unlockWrites(id, minutes, reason, confirmation));
  },
}));

export const useActiveConnection = () =>
  useApp((s) => s.workspace.connections.find((c) => c.id === s.activeConnectionId) ?? null);
