import { create } from "zustand";
import { api, type Environment, type Workspace } from "../api";
import type { Unlocks } from "../safety/environment";

export type Rail = "explorer" | "saved" | "history" | "diagram" | "dashboards" | "insights" | "settings";
export type TreeMode = "groups" | "env";
export type Theme = "dark" | "light";

export type DialogState =
  | { kind: "group"; id: string | null; parent: string | null }
  | { kind: "connection"; id: string | null; group: string | null }
  | null;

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

  load(): Promise<void>;
  setWorkspace(ws: Workspace): void;
  openDialog(d: DialogState): void;
  closeDialog(): void;
  showSnack(icon: string, text: string): void;
  clearSnack(): void;
  /** Opens every group above `groupId`, so a new connection is visible. */
  revealGroup(groupId: string): void;
  selectConnection(id: string): void;
  setRail(rail: Rail): void;
  setTreeMode(mode: TreeMode): void;
  setEnvFilter(env: Environment | "all"): void;
  toggleExpanded(key: string): void;
  toggleTheme(): void;
  lock(id: string): void;
}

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

  async load() {
    const workspace = await api.getWorkspace();
    const expanded = Object.fromEntries(workspace.groups.map((g) => [`g:${g.id}`, true]));
    set({ workspace, loaded: true, expanded });
  },
  setWorkspace: (workspace) => set({ workspace }),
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
  selectConnection: (id) => set({ activeConnectionId: id }),
  setRail: (rail) => set({ rail }),
  setTreeMode: (treeMode) => set({ treeMode }),
  setEnvFilter: (envFilter) => set({ envFilter }),
  toggleExpanded: (key) => set({ expanded: { ...get().expanded, [key]: !get().expanded[key] } }),
  toggleTheme: () => {
    const theme = get().theme === "dark" ? "light" : "dark";
    document.documentElement.dataset.theme = theme;
    set({ theme });
  },
  lock: (id) => {
    const { [id]: _, ...rest } = get().unlocks;
    set({ unlocks: rest });
  },
}));

export const useActiveConnection = () =>
  useApp((s) => s.workspace.connections.find((c) => c.id === s.activeConnectionId) ?? null);
