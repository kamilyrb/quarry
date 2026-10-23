// Mirrors src-tauri/src/domain.rs. Keep the two in sync.

export type Environment = "local" | "dev" | "staging" | "prod";

export const ENVIRONMENTS: Environment[] = ["prod", "staging", "dev", "local"];

export interface Group {
  id: string;
  name: string;
  icon: string;
  parent: string | null;
  sshHost: string | null;
}

export interface Connection {
  id: string;
  name: string;
  group: string;
  env: Environment;
  host: string;
  port: number;
  database: string;
  user: string;
  readOnly: boolean;
}

export interface Workspace {
  groups: Group[];
  connections: Connection[];
}

export interface ApiError {
  code: string;
  message: string;
}

export interface Api {
  getWorkspace(): Promise<Workspace>;
  upsertGroup(group: Group): Promise<Workspace>;
  upsertConnection(connection: Connection): Promise<Workspace>;
}
