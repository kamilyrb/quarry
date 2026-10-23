import { create } from "zustand";
import { api, type Environment, type Workspace } from "../api";
import type { Unlocks } from "../safety/environment";

export type Rail = "explorer" | "saved" | "history" | "diagram" | "dashboards" | "insights" | "settings";
export type TreeMode = "groups" | "env";
export type Theme = "dark" | "light";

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

  load(): Promise<void>;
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

  async load() {
    const workspace = await api.getWorkspace();
    const expanded = Object.fromEntries(workspace.groups.map((g) => [`g:${g.id}`, true]));
    set({ workspace, loaded: true, expanded });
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
