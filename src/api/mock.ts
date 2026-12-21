// In-memory backend so the UI runs in a plain browser (`npm run dev`) without Tauri.
import { creationNeedsConfirmation, opensReadOnly, protectedChanges } from "../safety/connection";
import { inheritedSsh } from "../safety/environment";
import { MAX_ROW_LIMIT, UNLOCK_MINUTES } from "./types";
import type { Api, ApiError, AskSettings, EditTarget, Health, SavedQuery, RelationDetails, SchemaGraph, AuditRecord, HistoryEntry, HistoryOutcome, ColumnInfo, Relation, SchemaTree, Connection, Group, QueryResult, SessionMode, Statement, StatementKind, Workspace } from "./types";

const conn = (c: Omit<Connection, "port" | "readOnly"> & Partial<Connection>): Connection => ({ engine: "postgres", port: 5432, readOnly: false, ...c });

const sample: Workspace = {
  groups: [
    { id: "platform", name: "Acme Platform", icon: "hub", parent: null, sshHost: "bastion.acme.internal" },
    { id: "platform-eu", name: "EU Region", icon: "public", parent: "platform", sshHost: "bastion-eu.acme.internal" },
    { id: "analytics", name: "Analytics", icon: "analytics", parent: null, sshHost: null },
    { id: "personal", name: "Personal", icon: "person", parent: null, sshHost: null },
  ],
  connections: [
    conn({ id: "dev", name: "dev", group: "platform", env: "dev", host: "dev-db.internal", database: "app", user: "app_rw", aiAccess: "read" }),
    conn({ id: "staging", name: "staging", group: "platform", env: "staging", host: "stg-db.internal", database: "app", user: "app_rw" }),
    conn({ id: "prod", name: "prod", group: "platform", env: "prod", host: "prod-db-01.internal", database: "app_prod", user: "kamil_ro" }),
    conn({ id: "prod-eu", name: "prod-eu", group: "platform-eu", env: "prod", host: "prod-eu-db.internal", database: "app_prod", user: "kamil_ro" }),
    conn({ id: "wh-dev", name: "warehouse-dev", group: "analytics", env: "dev", host: "wh-dev.internal", database: "warehouse", user: "analyst" }),
    conn({ id: "wh", name: "warehouse", group: "analytics", env: "prod", host: "analytics.internal", database: "warehouse", user: "readonly_role", aiAccess: "schema" }),
    conn({ id: "local", name: "local-pg", group: "personal", env: "local", host: "localhost", database: "app_dev", user: "kamil" }),
  ],
};

const rel = (oid: number, schema: string, name: string, kind: Relation["kind"], estimatedRows: number | null = null): Relation =>
  ({ oid, schema, name, kind, estimatedRows, comment: null });

const sampleSchema: SchemaTree = {
  schemas: ["billing", "public"],
  relations: [
    rel(1, "public", "users", "table", 2500),
    rel(2, "public", "orders", "table", 184_000),
    rel(3, "public", "order_lines", "table", 912_000),
    rel(4, "public", "events", "partitioned-table", 12_400_000),
    rel(5, "public", "active_users", "view"),
    rel(6, "public", "daily_revenue", "materialized-view", 730),
    rel(7, "public", "users_id_seq", "sequence"),
    rel(8, "billing", "invoices", "table", 51_000),
  ],
  functions: [
    { oid: 100, schema: "public", name: "full_name", arguments: "u users", kind: "function" },
    { oid: 101, schema: "billing", name: "close_month", arguments: "month date", kind: "procedure" },
  ],
};

const col = (name: string, type: string, extra: Partial<ColumnInfo> = {}): ColumnInfo =>
  ({ name, type, notNull: false, primaryKey: false, foreignKey: false, default: null, comment: null, ...extra });

const sampleColumns: Record<number, ColumnInfo[]> = {
  1: [col("id", "bigint", { notNull: true, primaryKey: true, default: "nextval('users_id_seq'::regclass)" }), col("email", "text", { notNull: true }),
    col("active", "boolean", { notNull: true, default: "true" }), col("created_at", "timestamp with time zone", { default: "now()" })],
  2: [col("id", "bigint", { notNull: true, primaryKey: true }), col("user_id", "bigint", { notNull: true, foreignKey: true }),
    col("total", "numeric(10,2)", { notNull: true, comment: "in EUR" }), col("status", "order_status")],
};

/**
 * Rough first-keyword guess so the UI can be previewed. NOT a safety layer: the real classifier is
 * src-tauri/src/classifier.rs (pg_query, fail closed).
 */
export function mockClassify(sql: string): Statement[] {
  const kindOf = (word: string): StatementKind => {
    if (["select", "values", "table", "show", "explain", "with"].includes(word)) return "read";
    if (["insert", "update", "delete", "merge", "truncate", "copy", "do", "call"].includes(word)) return "write";
    if (["begin", "start", "commit", "rollback", "savepoint", "end", "abort"].includes(word)) return "tx-control";
    if (["set", "reset", "discard"].includes(word)) return "session";
    return "ddl";
  };
  const out: Statement[] = [];
  let offset = 0;
  for (const part of sql.split(";")) {
    const text = part.trim();
    if (text) {
      const start = offset + part.indexOf(text);
      const kind = kindOf(text.split(/\s+/)[0].toLowerCase());
      const risks: Statement["risks"] = [];
      if (/^(update|delete)\b/i.test(text) && !/\bwhere\b/i.test(text)) {
        risks.push(text.toLowerCase().startsWith("update") ? "update-without-where" : "delete-without-where");
      }
      if (/^drop\b/i.test(text)) risks.push("drop");
      if (/^truncate\b/i.test(text)) risks.push("truncate");
      out.push({ kind, risks, start, end: start + text.length });
    }
    offset += part.length + 1;
  }
  return out;
}

const fail = (error: ApiError): never => {
  throw error;
};

/** Rough stand-in for the backend's pg_query masking; NOT a safety layer (src-tauri/src/history.rs). */
export function mockMask(sql: string): string {
  let n = 0;
  return sql
    .replace(/--[^\n]*|\/\*[\s\S]*?\*\//g, "")
    .replace(/'(?:[^']|'')*'|\b\d+(?:\.\d+)?\b/g, () => `$${++n}`)
    .replace(/\s+/g, " ")
    .trim();
}

const historyOutcome = (code: ApiError["code"]): HistoryOutcome | null =>
  code === "not_connected" || code === "empty_query" ? null
    : code === "cancelled" ? "cancelled"
      : ["read_only_violation", "volatile_function", "unsafe_session", "confirmation_required", "audit"].includes(code) ? "blocked"
        : "error";

export function createMockApi(initial: Workspace = sample): Api {
  let ws: Workspace = structuredClone(initial);
  const sessions = new Map<string, SessionMode>();
  /** Connection id -> epoch ms; same rules as the backend (ADR-0016). */
  const unlocks = new Map<string, number>();
  const unlockedUntil = (id: string) => {
    const until = unlocks.get(id);
    return until && until > Date.now() ? new Date(until).toISOString() : null;
  };
  const info = (connectionId: string, c: Connection, mode: SessionMode) =>
    ({ connectionId, mode, serverVersion: "16.4 (mock)", encrypted: c.host !== "localhost", warnings: [], unlockedUntil: unlockedUntil(connectionId),
      tunnel: inheritedSsh(ws.groups, c.group) });
  const save = (connection: Connection) => {
    const taken = ws.connections.some((c) => c.id !== connection.id && c.name.trim().toLowerCase() === connection.name.trim().toLowerCase());
    if (!connection.name.trim()) fail({ code: "invalid", message: "connection has no name" });
    if (taken) fail({ code: "invalid", message: `another connection is already named '${connection.name}'` });
    ws = { ...ws, connections: upsert(ws.connections, connection) };
    sessions.delete(connection.id);
    return structuredClone(ws);
  };
  const history: HistoryEntry[] = [];
  const stamp = new Date().toISOString();
  let saved: SavedQuery[] = [
    { id: "s1", name: "Refunds in the last 24h", folder: "Support", description: "Orders refunded since yesterday",
      sql: "SELECT o.id, u.email, o.total\nFROM orders o\nJOIN users u ON u.id = o.user_id\nWHERE o.status = 'refunded'\n  AND o.created_at > now() - interval '1 day';",
      kind: "read", connectionId: "prod", created: stamp, updated: stamp },
    { id: "s2", name: "Orders of a user", folder: "Support", description: null,
      sql: "SELECT * FROM orders WHERE user_id = :user_id AND created_at >= :since ORDER BY created_at DESC;",
      kind: "read", connectionId: null, created: stamp, updated: stamp },
    { id: "s3", name: "Close a stuck order", folder: "Ops/Fixes", description: "Needs a write unlock on production",
      sql: "UPDATE orders SET status = 'closed' WHERE id = :order_id;", kind: "write", connectionId: "prod", created: stamp, updated: stamp },
  ];
  const audit: AuditRecord[] = [];
  // The Ask panel (ADR-0035). The mock starts with a key so the panel can be tried at once.
  let askSettings: AskSettings = { provider: "claude-code", model: "", endpoint: null, baseUrl: "", hasKey: true };
  const destination = () => askSettings.provider === "claude-code" ? "claude-code" : `anthropic ${askSettings.baseUrl}`;
  /** Protected connection id -> the destination its name was typed for. */
  const askConfirmed = new Map<string, string>();
  const askCancelled = new Set<string>();
  /** Answers in progress: request id to connection id. */
  const askRunning = new Map<string, string>();
  const auditLine = (connectionId: string) => {
    const c = ws.connections.find((x) => x.id === connectionId)!;
    return { at: new Date().toISOString(), connection_id: c.id, connection: c.name, env: c.env, host: c.host, port: c.port, database: c.database, user: c.user };
  };
  const record = (connectionId: string, sql: string, result: QueryResult | null, error: ApiError | null) => {
    const outcome: HistoryOutcome | null = error ? historyOutcome(error.code) : "ok";
    const c = ws.connections.find((x) => x.id === connectionId);
    const text = sql.trim().replace(/;\s*$/, "");
    if (!outcome || !c || !text) return;
    const masked = c.env === "prod" || c.env === "staging";
    const stored = masked ? mockMask(text) : text;
    const last = history[0];
    const entry: HistoryEntry = {
      id: (last?.id ?? 0) + 1, at: new Date().toISOString(), connectionId, connectionName: c.name, env: c.env, database: c.database,
      sql: stored, masked, truncated: false, kind: result?.statement.kind ?? mockClassify(text)[0]?.kind ?? null, outcome,
      errorCode: error?.code ?? null, sqlstate: error?.sqlstate ?? null, error: error && !masked ? error.message : null,
      rows: result?.rowsAffected ?? null, durationMs: result?.durationMs ?? null, runs: 1, source: "console",
    };
    if (last && last.connectionId === connectionId && last.sql === stored) history[0] = { ...entry, id: last.id, runs: last.runs + 1 };
    else history.unshift(entry);
  };
  const upsert = <T extends { id: string }>(list: T[], item: T) => {
    const i = list.findIndex((x) => x.id === item.id);
    return i < 0 ? [...list, item] : list.map((x, j) => (j === i ? item : x));
  };
  const run = (connectionId: string, sql: string, rowLimit = 1000, confirmation?: string): QueryResult => {
    const mode = sessions.get(connectionId) ?? fail({ code: "not_connected", message: "not connected" });
    const stmts = mockClassify(sql);
    if (stmts.length === 0) fail({ code: "empty_query", message: "nothing to run" });
    if (stmts.length > 1) fail({ code: "multiple_statements", message: "run one statement at a time" });
    const statement = stmts[0];
    const unlockedWrite = unlockedUntil(connectionId) && (statement.kind === "write" || statement.kind === "ddl");
    if (unlockedWrite) {
      const c = ws.connections.find((x) => x.id === connectionId)!;
      if (confirmation !== c.database) fail({ code: "confirmation_required", message: "type the database name to run a write on production" });
      audit.unshift({ ...auditLine(connectionId), event: "write", statement: sql.trim(), kind: statement.kind, truncated: false, redacted: false });
      audit.unshift({ ...auditLine(connectionId), event: "write-result", outcome: "committed", rows_affected: 1, error: null });
    } else if (mode === "read-only" && statement.kind !== "read") {
      fail({
        code: "read_only_violation",
        message: `${statement.kind} statement is not allowed on a read-only connection`,
        kind: statement.kind,
        start: statement.start,
        end: statement.end,
      });
    }
    if (statement.kind !== "read") {
      return { statement, columns: [], rows: [], truncated: false, rowsAffected: 1, durationMs: 3 };
    }
    // `users` has 2,500 rows so the row limit and "fetch more" can be tried.
    const total = /\busers\b/i.test(sql) ? 2500 : 25;
    const limit = Math.min(Math.max(1, rowLimit), MAX_ROW_LIMIT);
    const rows = Array.from({ length: Math.min(total, limit) }, (_, i) =>
      [String(i + 1), `user${i + 1}@example.com`, i % 3 === 0, i % 7 === 0 ? null : "2026-10-24 10:00:00+00"]);
    return {
      statement,
      // `SELECT * FROM users` comes from one table (oid 1), so the grid can be edited.
      columns: (() => {
        const fromUsers = /^\s*select\s+\*\s+from\s+(public\.)?users\b/i.test(sql);
        return [["id", "int8"], ["email", "text"], ["active", "bool"], ["created_at", "timestamptz"]].map(([name, type], i) =>
          ({ name, type, tableOid: fromUsers ? 1 : null, columnId: fromUsers ? i + 1 : null }));
      })(),
      rows,
      truncated: total > limit,
      rowsAffected: total > limit ? null : rows.length,
      durationMs: 12,
    };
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
      const existing = ws.connections.find((c) => c.id === connection.id);
      if (existing ? protectedChanges(existing, connection).length > 0 : creationNeedsConfirmation(connection)) {
        fail({ code: "confirmation_required", message: `changing '${connection.name}' needs a typed confirmation of its name` });
      }
      return save(connection);
    },
    async confirmConnectionChange(connection, confirmation) {
      const existing = ws.connections.find((c) => c.id === connection.id);
      const needed = existing ? protectedChanges(existing, connection).length > 0 : creationNeedsConfirmation(connection);
      if (needed && confirmation !== (existing ?? connection).name) {
        fail({ code: "confirmation_required", message: "confirmation does not match the connection name" });
      }
      return save(connection);
    },
    async deleteConnection(connectionId, confirmation) {
      const c = ws.connections.find((x) => x.id === connectionId) ?? fail({ code: "invalid", message: `unknown connection ${connectionId}` });
      if (opensReadOnly(c) && confirmation !== c.name) {
        fail({ code: "confirmation_required", message: `deleting '${c.name}' needs a typed confirmation of its name` });
      }
      sessions.delete(connectionId);
      unlocks.delete(connectionId);
      ws = { ...ws, connections: ws.connections.filter((x) => x.id !== connectionId) };
      return structuredClone(ws);
    },
    async deleteGroup(groupId) {
      if (ws.groups.some((g) => g.parent === groupId) || ws.connections.some((c) => c.group === groupId)) {
        fail({ code: "invalid", message: "only empty groups can be deleted; move or delete its connections and subgroups first" });
      }
      ws = { ...ws, groups: ws.groups.filter((g) => g.id !== groupId) };
      return structuredClone(ws);
    },
    async setPassword() {},
    async testConnection(connection) {
      if (!connection.host.trim()) fail({ code: "db", message: "could not resolve host" });
      const mode: SessionMode = opensReadOnly(connection) ? "read-only" : "read-write";
      return { ...info(connection.id, connection, mode), unlockedUntil: null };
    },
    async connect(connectionId) {
      const c = ws.connections.find((x) => x.id === connectionId) ?? fail({ code: "invalid", message: `unknown connection ${connectionId}` });
      // Same rule as the backend: the mode comes from the stored connection.
      const mode: SessionMode = opensReadOnly(c) ? "read-only" : "read-write";
      sessions.set(connectionId, mode);
      unlocks.delete(connectionId);
      return info(connectionId, c, mode);
    },
    async disconnect(connectionId) {
      sessions.delete(connectionId);
      unlocks.delete(connectionId);
    },
    async unlockWrites(connectionId, minutes, reason, confirmation) {
      const mode = sessions.get(connectionId) ?? fail({ code: "not_connected", message: "not connected" });
      const c = ws.connections.find((x) => x.id === connectionId)!;
      if (c.env !== "prod" || mode !== "read-only") fail({ code: "invalid", message: "write unlock is only for production connections" });
      if (!(UNLOCK_MINUTES as readonly number[]).includes(minutes)) fail({ code: "invalid", message: "unlock for 5, 10 or 30 minutes only" });
      if (!reason.trim()) fail({ code: "invalid", message: "a reason is required to unlock writes" });
      if (confirmation !== c.database) fail({ code: "confirmation_required", message: "type the database name to unlock writes" });
      unlocks.set(connectionId, Date.now() + minutes * 60_000);
      audit.unshift({ ...auditLine(connectionId), event: "unlock", minutes, reason: reason.trim() });
      return info(connectionId, c, mode);
    },
    async lockWrites(connectionId) {
      const mode = sessions.get(connectionId) ?? fail({ code: "not_connected", message: "not connected" });
      if (unlockedUntil(connectionId)) audit.unshift({ ...auditLine(connectionId), event: "lock" });
      unlocks.delete(connectionId);
      return info(connectionId, ws.connections.find((x) => x.id === connectionId)!, mode);
    },
    async executeQuery(connectionId, sql, rowLimit, confirmation) {
      try {
        const result = run(connectionId, sql, rowLimit, confirmation);
        record(connectionId, sql, result, null);
        return result;
      } catch (e) {
        record(connectionId, sql, null, e as ApiError);
        throw e;
      }
    },
    async databaseHealth(connectionId) {
      if (!sessions.has(connectionId)) fail({ code: "not_connected", message: "not connected" });
      const now = Date.now() / 1000, h = 3600, day = 24 * h;
      const table = (oid: number, schema: string, name: string, rows: number, extra: Partial<Health["tables"][number]> = {}): Health["tables"][number] => ({
        oid, schema, name, estimatedRows: rows, estimatedBytes: rows * 120, liveRows: rows, deadRows: Math.round(rows * 0.02),
        modifiedSinceAnalyze: Math.round(rows * 0.01), lastVacuum: null, lastAutovacuum: now - 3 * h, lastAnalyze: null, lastAutoanalyze: now - 5 * h,
        vacuumCount: 0, autovacuumCount: 40, analyzeCount: 1, autoanalyzeCount: 60, xidAge: 12_000_000, mxidAge: 3_000,
        vacuumThreshold: 50 + 0.2 * rows, analyzeThreshold: 50 + 0.1 * rows, autovacuumEnabled: true, ...extra,
      });
      const health: Health = {
        database: { name: "app", xidAge: 186_000_000, mxidAge: 12_000, freezeMaxAge: 200_000_000, multixactFreezeMaxAge: 400_000_000,
          autovacuum: true, inRecovery: false, serverStarted: now - 40 * day, statsReset: now - 30 * day, fullVisibility: false },
        tables: [
          table(1, "public", "users", 2500),
          table(2, "public", "orders", 184_000, { deadRows: 61_000, lastAutovacuum: now - 9 * day }),
          table(3, "public", "order_lines", 912_000, { modifiedSinceAnalyze: 410_000, lastAutoanalyze: now - 12 * day }),
          table(4, "public", "events", 12_400_000, { xidAge: 1_210_000_000, lastAutovacuum: now - 40 * day }),
          table(8, "billing", "invoices", 51_000, { autovacuumEnabled: false, deadRows: 22_000, lastAutovacuum: null }),
          table(9, "public", "staging_import", 0, { lastAutovacuum: null, lastAutoanalyze: null, autovacuumCount: 0, autoanalyzeCount: 0, liveRows: 3000, modifiedSinceAnalyze: 3000 }),
        ],
        vacuums: [{ pid: 4242, table: "public.events", phase: "scanning heap", heapBlocksTotal: 160_000, heapBlocksScanned: 52_000, heapBlocksVacuumed: 40_000, indexPasses: 0, autovacuum: true, runningSeconds: 640 }],
        xminHolders: [
          { kind: "session", id: "31877", age: 4_200_000, state: "idle in transaction", user: "report_job", application: "metabase", since: now - 2 * h },
          { kind: "slot", id: "old_replica", age: 950_000, state: "inactive", user: null, application: "physical", since: null },
        ],
      };
      return structuredClone(health);
    },
    async schemaGraph(connectionId, schema) {
      if (!sessions.has(connectionId)) fail({ code: "not_connected", message: "not connected" });
      const end = (oid: number, columns: string[]) => {
        const r = sampleSchema.relations.find((x) => x.oid === oid)!;
        return { oid, schema: r.schema, table: r.name, columns };
      };
      const graph: SchemaGraph = {
        schema,
        tables: sampleSchema.relations.filter((r) => r.schema === schema && r.kind !== "sequence").map((r) => ({
          oid: r.oid, name: r.name, kind: r.kind,
          columns: (sampleColumns[r.oid] ?? [col("id", "bigint", { notNull: true, primaryKey: true })])
            .map(({ name, type, notNull, primaryKey, foreignKey }) => ({ name, type, notNull, primaryKey, foreignKey })),
        })),
        foreignKeys: [
          { oid: 500, name: "orders_user_id_fkey", from: end(2, ["user_id"]), to: end(1, ["id"]) },
          { oid: 501, name: "order_lines_order_id_fkey", from: end(3, ["order_id"]), to: end(2, ["id"]) },
          { oid: 502, name: "invoices_order_id_fkey", from: end(8, ["order_id"]), to: end(2, ["id"]) },
        ].filter((k) => k.from.schema === schema || k.to.schema === schema),
      };
      return structuredClone(graph);
    },
    async describeRelation(connectionId, relation) {
      if (!sessions.has(connectionId)) fail({ code: "not_connected", message: "not connected" });
      const r = sampleSchema.relations.find((x) => x.oid === relation) ?? fail({ code: "invalid", message: "the object no longer exists" });
      const columns = (sampleColumns[relation] ?? []).map((c) => ({ ...c, identity: null, generated: null, collation: null }));
      const q = `${r.schema}.${r.name}`;
      const details: RelationDetails = {
        oid: r.oid, schema: r.schema, name: r.name, kind: r.kind, comment: r.comment, columns,
        constraints: [
          ...columns.filter((c) => c.primaryKey).map((c) => ({ name: `${r.name}_pkey`, kind: "primary-key" as const, definition: `PRIMARY KEY (${c.name})` })),
          ...columns.filter((c) => c.foreignKey).map((c) => ({ name: `${r.name}_${c.name}_fkey`, kind: "foreign-key" as const, definition: `FOREIGN KEY (${c.name}) REFERENCES public.users(id)` })),
        ],
        indexes: columns.filter((c) => c.primaryKey).map((c) => ({ name: `${r.name}_pkey`, definition: `CREATE UNIQUE INDEX ${r.name}_pkey ON ${q} USING btree (${c.name})`, method: "btree", unique: true, primary: true, constraint: true })),
        referencedBy: relation === 1 ? [{ name: "orders_user_id_fkey", from: "public.orders", definition: "FOREIGN KEY (user_id) REFERENCES public.users(id)" }] : [],
        triggers: [],
        ddl: r.kind === "view" || r.kind === "materialized-view"
          ? `CREATE VIEW ${q} AS\n SELECT 1;\n`
          : `CREATE TABLE ${q} (\n${columns.map((c) => `    ${c.name} ${c.type}${c.default ? ` DEFAULT ${c.default}` : ""}${c.notNull ? " NOT NULL" : ""}`).join(",\n")}\n);\n`,
      };
      return structuredClone(details);
    },
    async listHistory(query = {}) {
      const q = query.search?.trim().toLowerCase();
      return structuredClone(history
        .filter((h) => (!q || h.sql?.toLowerCase().includes(q) || h.connectionName.toLowerCase().includes(q))
          && (!query.connectionId || h.connectionId === query.connectionId)
          && (query.before === undefined || h.id < query.before))
        .slice(0, query.limit ?? 200));
    },
    async clearHistory() {
      history.length = 0;
    },
    async readAuditLog(limit = 500) {
      return structuredClone(audit.slice(0, limit));
    },
    async getAskSettings() {
      return { ...askSettings };
    },
    async setAskSettings(settings, apiKey) {
      const model = settings.model.trim();
      const cli = settings.provider === "claude-code";
      const endpoint = cli ? null : settings.endpoint?.trim().replace(/\/+$/, "") || null;
      if (cli && apiKey) fail({ code: "invalid", message: "Claude Code uses its own sign-in and takes no API key" });
      if (!cli && !model) fail({ code: "invalid", message: "choose a model" });
      if (endpoint && !/^(https:\/\/|http:\/\/(localhost|127\.0\.0\.1)([:/]|$))/.test(endpoint)) {
        fail({ code: "invalid", message: "the endpoint must use https (http is allowed for localhost only): the API key is sent to it" });
      }
      const from = askSettings.hasKey ? destination() : null;
      const baseUrl = cli ? "" : endpoint ?? "https://api.anthropic.com";
      const moved = from !== (cli ? "claude-code" : `anthropic ${baseUrl}`);
      askSettings = { provider: settings.provider, model, endpoint, baseUrl, hasKey: cli || apiKey ? true : moved ? false : askSettings.hasKey };
      if (moved) {
        for (const c of ws.connections) {
          if ((c.aiAccess ?? "off") !== "off") audit.unshift({ ...auditLine(c.id), event: "ai-provider", from, to: destination() });
        }
      }
      return { ...askSettings };
    },
    async deleteAskApiKey() {
      askSettings = { ...askSettings, hasKey: false };
      return { ...askSettings };
    },
    async ask(request, onEvent) {
      askRunning.set(request.id, request.connectionId);
      try { await (async () => {
      const c = ws.connections.find((x) => x.id === request.connectionId) ?? fail({ code: "invalid", message: `unknown connection ${request.connectionId}` });
      const level = c.aiAccess ?? "off";
      if (level === "off") fail({ code: "invalid", message: `Quarry does not allow this for '${c.name}' (AI access: off); it can be changed in the connection's settings` });
      if (!askSettings.hasKey) fail({ code: "invalid", message: "no API key is stored for the model provider as it is set now; open the Ask settings and save them with the key" });
      if ((c.env === "prod" || opensReadOnly(c)) && askConfirmed.get(c.id) !== destination()) {
        if (request.confirmation !== c.name) {
          fail({ code: "confirmation_required", message: `sending '${c.name}' to ${destination()} for the first time needs a typed confirmation of its name` });
        }
        audit.unshift({ ...auditLine(c.id), event: "ai-provider-confirmed", provider: destination() });
        askConfirmed.set(c.id, destination());
      }
      // A canned answer, streamed in pieces like the real one.
      const pause = async () => {
        await new Promise((r) => setTimeout(r, 60));
        if (askCancelled.delete(request.id)) fail({ code: "cancelled", message: "cancelled before it started" });
      };
      const say = async (text: string) => {
        for (const piece of text.match(/\S+\s*|\s+/g) ?? []) {
          await pause();
          onEvent({ type: "text", text: piece });
        }
      };
      const tool = async (name: string, input: Record<string, unknown>) => {
        await pause();
        onEvent({ type: "tool", name, input, error: null });
      };
      const sql = request.text.trim().replace(/;\s*$/, "");
      if (request.action === "generate") {
        const query = "SELECT date_trunc('day', created_at) AS day, count(*) AS signups\nFROM public.users\nWHERE created_at >= now() - interval '7 days'\nGROUP BY 1\nORDER BY 1;";
        await say("Looking at the schema first. ");
        await tool("search_schema", { text: "users" });
        await tool("describe_table", { schema: "public", table: "users" });
        if (level === "read") {
          await tool("run_query", { sql: "SELECT count(*) FROM public.users WHERE created_at >= now() - interval '7 days'" });
          record(c.id, "SELECT count(*) FROM public.users WHERE created_at >= now() - interval '7 days'", null, null);
          history[0] = { ...history[0], source: "ask", kind: "read", rows: 1, durationMs: 4 };
        }
        await say(`\n\n(mock answer) There were **1,284 signups** in the last week, most on \`2026-12-18\`:\n\n| day | signups |\n|---|---:|\n| 2026-12-18 | 231 |\n| 2026-12-19 | 187 |\n\nThe statement:\n\n\`\`\`sql\n${query}\n\`\`\`\n\nIt only reads \`public.users\`; \`created_at\` is a timestamptz, so days follow the session time zone.`);
      } else if (request.action === "explain") {
        await say(`(mock answer) This statement reads from the tables it names and changes nothing:\n\n\`\`\`sql\n${sql}\n\`\`\`\n\nIt returns one row per match; add a LIMIT if the table is large.`);
      } else {
        await tool("search_schema", { text: "users" });
        await say(`(mock answer) The error was: ${request.error ?? "(no message)"}\n\nA likely fix:\n\n\`\`\`sql\nSELECT id, email FROM public.users LIMIT 100;\n\`\`\`\n\nCheck the column names against the table before running it.`);
      }
      })(); } finally { askRunning.delete(request.id); }
    },
    async getAiActivity() {
      const asking = new Set(askRunning.values());
      // The preview shows one connection Claude Code "just used"; tests start with none.
      const lastMcp = new Map<string, string>(initial === sample ? [["dev", new Date(Date.now() - 60_000).toISOString()]] : []);
      for (const h of history) if (h.source === "mcp" && !lastMcp.has(h.connectionId)) lastMcp.set(h.connectionId, h.at);
      return [...new Set([...asking, ...lastMcp.keys()])].map((id) => ({ connectionId: id, asking: asking.has(id), lastMcp: lastMcp.get(id) ?? null }));
    },
    async cancelAsk(id) {
      askCancelled.add(id);
    },
    async fetchPage(connectionId, sql, offset, limit) {
      if (!/^\s*(select|with|values|table)\b/i.test(sql)) fail({ code: "invalid", message: "only a SELECT can be paged or exported in full" });
      const full = run(connectionId, sql, MAX_ROW_LIMIT);
      const total = /\busers\b/i.test(sql) ? 2500 : 25;
      const rows = Array.from({ length: Math.max(0, Math.min(limit, total - offset)) }, (_, i) => {
        const n = offset + i + 1;
        return [String(n), `user${n}@example.com`, n % 3 === 1, n % 7 === 1 ? null : "2026-10-24 10:00:00+00"] as QueryResult["rows"][number];
      });
      return { ...full, rows, truncated: offset + limit < total, rowsAffected: null };
    },
    async exportQuery(connectionId, sql, format, header, fileName) {
      const page = await this.fetchPage(connectionId, sql, 0, MAX_ROW_LIMIT);
      if (format === "xlsx") {
        const path = await this.exportXlsx(fileName, page.columns, page.rows);
        return path ? { path, bytes: 0, rows: page.rows.length } : null;
      }
      const body = format === "json"
        ? JSON.stringify(page.rows.map((r) => Object.fromEntries(r.map((v, i) => [page.columns[i].name, v]))), null, 2)
        : [...(header ? [page.columns.map((c) => c.name)] : []), ...page.rows].map((r) => r.map((v) => (v === null ? "" : String(v))).join(format === "tsv" ? "\t" : ",")).join("\n");
      const path = await this.exportToFile(fileName, body);
      return path ? { path, bytes: body.length, rows: format === "json" ? page.rows.length : null } : null;
    },
    async chooseCertificate() {
      return "/Users/you/certs/rds-global-bundle.pem";
    },
    async exportXlsx(fileName) {
      // The browser preview has no XLSX writer; it only reports where the file would be.
      return `Downloads/${fileName}`;
    },
    async exportToFile(fileName, contents) {
      // The browser preview downloads instead of showing a save dialog.
      const url = URL.createObjectURL(new Blob([contents], { type: "text/plain;charset=utf-8" }));
      const a = Object.assign(document.createElement("a"), { href: url, download: fileName });
      a.click();
      setTimeout(() => URL.revokeObjectURL(url), 1000);
      return `Downloads/${fileName}`;
    },
    async listSavedQueries() {
      const key = (q: SavedQuery) => `${q.folder.toLowerCase()}\u0000${q.name.toLowerCase()}`;
      return structuredClone([...saved].sort((a, b) => key(a).localeCompare(key(b))));
    },
    async saveQuery(input) {
      const name = input.name.trim();
      const folder = input.folder.split("/").map((p) => p.trim()).filter(Boolean).join("/");
      if (!name) fail({ code: "invalid", message: "a saved query needs a name" });
      if (!input.sql.trim()) fail({ code: "invalid", message: "there is no SQL to save" });
      if (saved.some((q) => q.id !== input.id && q.folder === folder && q.name.toLowerCase() === name.toLowerCase())) {
        fail({ code: "invalid", message: `a saved query named '${name}' already exists in this folder` });
      }
      const now = new Date().toISOString();
      const prev = input.id ? saved.find((q) => q.id === input.id) ?? fail({ code: "invalid", message: "that saved query no longer exists" }) : null;
      const q: SavedQuery = { id: prev?.id ?? crypto.randomUUID(), name, folder, description: input.description?.trim() || null, sql: input.sql,
        kind: input.kind, connectionId: input.connectionId, created: prev?.created ?? now, updated: now };
      saved = prev ? saved.map((x) => (x.id === q.id ? q : x)) : [...saved, q];
      return structuredClone(q);
    },
    async deleteSavedQuery(id) {
      saved = saved.filter((q) => q.id !== id);
    },

    async cancelQuery() {},
    async editTarget(connectionId, table) {
      if (!sessions.has(connectionId)) fail({ code: "not_connected", message: "not connected" });
      const r = sampleSchema.relations.find((x) => x.oid === table) ?? fail({ code: "invalid", message: "the table no longer exists" });
      const cols = sampleColumns[table] ?? [];
      const target: EditTarget = {
        oid: table, schema: r.schema, name: r.name, primaryKey: cols.filter((c) => c.primaryKey).map((_, i) => i + 1),
        columns: cols.map((c, i) => ({ id: i + 1, name: c.name, type: c.type, notNull: c.notNull, hasDefault: !!c.default,
          identityAlways: false, generated: false, exact: !c.type.startsWith("timestamp"),
          comparable: c.type.startsWith("timestamp") ? null : ("exact" as const) })),
        problem: r.kind === "table" ? (cols.some((c) => c.primaryKey) ? null : "no-primary-key") : "not-a-table",
      };
      return target;
    },
    async previewEdits(connectionId, batch) {
      const t = await this.editTarget(connectionId, batch.table);
      const name = (id: number) => t.columns.find((c) => c.id === id)!.name;
      const lit = (v: string | null) => (v === null ? "NULL" : `'${v.replace(/'/g, "''")}'`);
      const where = (key: { column: number; value: string | null }[]) => key.map((k) => `${name(k.column)} = ${lit(k.value)}`).join(" AND ");
      return batch.edits.map((e) => e.op === "update"
        ? `UPDATE ${t.schema}.${t.name} SET ${e.set.map((f) => `${name(f.column)} = ${lit(f.value)}`).join(", ")} WHERE ${where(e.key)}`
        : e.op === "delete" ? `DELETE FROM ${t.schema}.${t.name} WHERE ${where(e.key)}`
          : e.values.length === 0 ? `INSERT INTO ${t.schema}.${t.name} DEFAULT VALUES`
            : `INSERT INTO ${t.schema}.${t.name} (${e.values.map((f) => name(f.column)).join(", ")}) VALUES (${e.values.map((f) => lit(f.value)).join(", ")})`);
    },
    async applyEdits(connectionId, batch, confirmation) {
      const mode = sessions.get(connectionId) ?? fail({ code: "not_connected", message: "not connected" });
      const c = ws.connections.find((x) => x.id === connectionId)!;
      if (mode === "read-only" && !unlockedUntil(connectionId)) fail({ code: "read_only_violation", message: "write statement is not allowed on a read-only connection" });
      if (mode === "read-only" && confirmation !== c.database) fail({ code: "confirmation_required", message: "type the database name to apply changes on production" });
      const statements = await this.previewEdits(connectionId, batch);
      if (mode === "read-only") {
        for (const st of statements) audit.unshift({ ...auditLine(connectionId), event: "write", statement: st, kind: "write", truncated: false, redacted: false });
        audit.unshift({ ...auditLine(connectionId), event: "write-result", outcome: "committed", rows_affected: statements.length, error: null });
      }
      // The mock keeps no table data; the grid applies the changes it sent.
      return { rows: batch.edits.map(() => null), statements };
    },
    async estimateRows(connectionId, sql) {
      if (!sessions.has(connectionId)) fail({ code: "not_connected", message: "not connected" });
      const [stmt] = mockClassify(sql);
      if (!stmt || stmt.kind !== "write" || !/^\s*(update|delete|insert|merge|with)\b/i.test(sql)) return { rows: null, reason: "not-a-dml", detail: null };
      const total = /\busers\b/i.test(sql) ? 2500 : /\borders\b/i.test(sql) ? 184_000 : 25;
      return { rows: /\bwhere\b/i.test(sql) ? Math.max(1, Math.round(total / 1000)) : total, reason: null, detail: null };
    },
    async classifySql(sql) {
      return mockClassify(sql);
    },
    async listEngines() {
      return [{ engine: "postgres", capabilities: ["read-only-transaction", "estimate", "health", "grid-edit", "diagram", "structure", "paging", "full-export"] }];
    },
    async listSchema(connectionId) {
      if (!sessions.has(connectionId)) fail({ code: "not_connected", message: "not connected" });
      return structuredClone(sampleSchema);
    },
    async listColumns(connectionId, relation) {
      if (!sessions.has(connectionId)) fail({ code: "not_connected", message: "not connected" });
      return structuredClone(sampleColumns[relation] ?? []);
    },
  };
}
