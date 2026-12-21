import { Channel, invoke } from "@tauri-apps/api/core";
import type { Api, AskEvent } from "./types";

export const tauriApi: Api = {
  getWorkspace: () => invoke("get_workspace"),
  upsertGroup: (group) => invoke("upsert_group", { group }),
  upsertConnection: (connection, password) => invoke("upsert_connection", { connection, password }),
  confirmConnectionChange: (connection, confirmation, password) =>
    invoke("confirm_connection_change", { connection, confirmation, password }),
  deleteConnection: (connectionId, confirmation) => invoke("delete_connection", { connectionId, confirmation }),
  deleteGroup: (groupId) => invoke("delete_group", { groupId }),
  setPassword: (connectionId, password) => invoke("set_password", { connectionId, password }),
  testConnection: (connection, password) => invoke("test_connection", { connection, password }),
  connect: (connectionId) => invoke("connect", { connectionId }),
  disconnect: (connectionId) => invoke("disconnect", { connectionId }),
  executeQuery: (connectionId, sql, rowLimit, confirmation) =>
    invoke("execute_query", { connectionId, sql, rowLimit, confirmation }),
  unlockWrites: (connectionId, minutes, reason, confirmation) =>
    invoke("unlock_writes", { connectionId, minutes, reason, confirmation }),
  lockWrites: (connectionId) => invoke("lock_writes", { connectionId }),
  cancelQuery: (connectionId) => invoke("cancel_query", { connectionId }),
  editTarget: (connectionId, table) => invoke("edit_target", { connectionId, table }),
  previewEdits: (connectionId, batch) => invoke("preview_edits", { connectionId, batch }),
  applyEdits: (connectionId, batch, confirmation) => invoke("apply_edits", { connectionId, batch, confirmation }),
  estimateRows: (connectionId, sql) => invoke("estimate_rows", { connectionId, sql }),
  classifySql: (sql, engine) => invoke("classify_sql", { sql, engine }),
  listEngines: () => invoke("list_engines"),
  listSchema: (connectionId) => invoke("list_schema", { connectionId }),
  listColumns: (connectionId, relation) => invoke("list_columns", { connectionId, relation }),
  databaseHealth: (connectionId) => invoke("database_health", { connectionId }),
  schemaGraph: (connectionId, schema) => invoke("schema_graph", { connectionId, schema }),
  describeRelation: (connectionId, relation) => invoke("describe_relation", { connectionId, relation }),
  listHistory: (query = {}) => invoke("list_history", { ...query }),
  clearHistory: () => invoke("clear_history"),
  readAuditLog: (limit) => invoke("read_audit_log", { limit }),
  fetchPage: (connectionId, sql, offset, limit) => invoke("fetch_page", { connectionId, sql, offset, limit }),
  exportQuery: (connectionId, sql, format, header, fileName) => invoke("export_query", { connectionId, sql, format, header, fileName }),
  chooseCertificate: () => invoke("choose_certificate"),
  exportToFile: (fileName, contents) => invoke("export_to_file", { fileName, contents }),
  exportXlsx: (fileName, columns, rows) =>
    invoke("export_xlsx", { fileName, columns: columns.map(({ name, type }) => ({ name, type })), rows }),
  listSavedQueries: () => invoke("list_saved_queries"),
  saveQuery: (query) => invoke("save_query", { query }),
  deleteSavedQuery: (id) => invoke("delete_saved_query", { id }),
  getAskSettings: () => invoke("get_ask_settings"),
  setAskSettings: (settings, apiKey) => invoke("set_ask_settings", { settings, apiKey }),
  deleteAskApiKey: () => invoke("delete_ask_api_key"),
  ask: (request, onEvent) => {
    const channel = new Channel<AskEvent>();
    channel.onmessage = onEvent;
    return invoke("ask", { request, onEvent: channel });
  },
  cancelAsk: (id) => invoke("cancel_ask", { id }),
  getAiActivity: () => invoke("get_ai_activity"),
};
