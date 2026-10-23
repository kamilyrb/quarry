// In-memory backend so the UI runs in a plain browser (`npm run dev`) without Tauri.
import type { Api, Connection, Group, Workspace } from "./types";

const conn = (c: Omit<Connection, "port" | "readOnly"> & Partial<Connection>): Connection => ({ port: 5432, readOnly: false, ...c });

const sample: Workspace = {
  groups: [
    { id: "platform", name: "SOCRadar Platform", icon: "hub", parent: null, sshHost: "bastion.socradar.internal" },
    { id: "platform-eu", name: "EU Region", icon: "public", parent: "platform", sshHost: "bastion-eu.socradar.internal" },
    { id: "analytics", name: "Analytics", icon: "analytics", parent: null, sshHost: null },
    { id: "personal", name: "Personal", icon: "person", parent: null, sshHost: null },
  ],
  connections: [
    conn({ id: "dev", name: "dev", group: "platform", env: "dev", host: "dev-db.internal", database: "app", user: "app_rw" }),
    conn({ id: "staging", name: "staging", group: "platform", env: "staging", host: "stg-db.internal", database: "app", user: "app_rw" }),
    conn({ id: "prod", name: "prod", group: "platform", env: "prod", host: "prod-db-01.internal", database: "app_prod", user: "kamil_ro" }),
    conn({ id: "prod-eu", name: "prod-eu", group: "platform-eu", env: "prod", host: "prod-eu-db.internal", database: "app_prod", user: "kamil_ro" }),
    conn({ id: "wh-dev", name: "warehouse-dev", group: "analytics", env: "dev", host: "wh-dev.internal", database: "warehouse", user: "analyst" }),
    conn({ id: "wh", name: "warehouse", group: "analytics", env: "prod", host: "analytics.internal", database: "warehouse", user: "readonly_role" }),
    conn({ id: "local", name: "local-pg", group: "personal", env: "local", host: "localhost", database: "app_dev", user: "kamil" }),
  ],
};

export function createMockApi(initial: Workspace = sample): Api {
  let ws: Workspace = structuredClone(initial);
  const upsert = <T extends { id: string }>(list: T[], item: T) => {
    const i = list.findIndex((x) => x.id === item.id);
    return i < 0 ? [...list, item] : list.map((x, j) => (j === i ? item : x));
  };
  return {
    async getWorkspace() {
      return structuredClone(ws);
    },
    async upsertGroup(group: Group) {
      ws = { ...ws, groups: upsert(ws.groups, group) };
      return structuredClone(ws);
    },
    async upsertConnection(connection: Connection) {
      ws = { ...ws, connections: upsert(ws.connections, connection) };
      return structuredClone(ws);
    },
  };
}
