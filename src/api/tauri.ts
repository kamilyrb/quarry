import { invoke } from "@tauri-apps/api/core";
import type { Api } from "./types";

export const tauriApi: Api = {
  getWorkspace: () => invoke("get_workspace"),
  upsertGroup: (group) => invoke("upsert_group", { group }),
  upsertConnection: (connection) => invoke("upsert_connection", { connection }),
  confirmConnectionChange: (connection, confirmation) => invoke("confirm_connection_change", { connection, confirmation }),
  setPassword: (connectionId, password) => invoke("set_password", { connectionId, password }),
  connect: (connectionId) => invoke("connect", { connectionId }),
  disconnect: (connectionId) => invoke("disconnect", { connectionId }),
  executeQuery: (connectionId, sql) => invoke("execute_query", { connectionId, sql }),
  cancelQuery: (connectionId) => invoke("cancel_query", { connectionId }),
  classifySql: (sql) => invoke("classify_sql", { sql }),
};
