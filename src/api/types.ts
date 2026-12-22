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

/** Mirrors `Engine` in src-tauri/src/domain.rs (ADR-0032). */
export type Engine = "postgres";

/** Mirrors `Capability` in src-tauri/src/driver.rs: optional features an engine may not have. */
export type Capability =
  | "read-only-transaction"
  | "estimate"
  | "health"
  | "grid-edit"
  | "diagram"
  | "structure"
  | "paging"
  | "full-export";

export interface EngineInfo {
  engine: Engine;
  capabilities: Capability[];
}

export interface Connection {
  id: string;
  name: string;
  group: string;
  /** Absent in workspaces saved before ADR-0032: PostgreSQL. */
  engine?: Engine;
  env: Environment;
  host: string;
  port: number;
  database: string;
  user: string;
  readOnly: boolean;
  /** PEM file with the CA certificate(s) to trust instead of the system's (ADR-0029). */
  caCert?: string | null;
  /** What a model may do with it, through the Ask panel or the MCP server for Claude Code (ADR-0034, ADR-0035); missing means off. */
  aiAccess?: AiAccess;
  /** The auth proxy Quarry starts to reach the database (ADR-0038). `host` is then the instance and `port` 5432. */
  proxy?: ProxySetting | null;
}

export type ProxyKind = "alloydb" | "cloud-sql";
export type ProxyNetwork = "public" | "private" | "psc";
/** Each proxy's own default network comes first. */
export const PROXY_NETWORKS: Record<ProxyKind, ProxyNetwork[]> = { alloydb: ["private", "public", "psc"], "cloud-sql": ["public", "private", "psc"] };

// Mirrors src-tauri/src/proxy.rs.
export interface ProxySetting {
  kind: ProxyKind;
  /** AlloyDB: projects/P/locations/R/clusters/C/instances/I. Cloud SQL: project:region:instance. */
  instance: string;
  network: ProxyNetwork;
}

/** Ordered: each level allows everything the one before it does. */
export type AiAccess = "off" | "schema" | "read";
export const AI_ACCESS: AiAccess[] = ["off", "schema", "read"];

export interface Workspace {
  groups: Group[];
  connections: Connection[];
}

// Mirrors src-tauri/src/classifier.rs.
export type StatementKind = "read" | "write" | "ddl" | "tx-control" | "session";
export type Risk = "update-without-where" | "delete-without-where" | "drop" | "truncate" | "side-effect-function";

export interface Statement {
  kind: StatementKind;
  risks: Risk[];
  /** Byte offsets into the submitted SQL (UTF-8), not JS string indices. */
  start: number;
  end: number;
}

// Mirrors src-tauri/src/db/mod.rs.
export type SessionMode = "read-only" | "read-write";

/** Risks the read-only layers cannot fully remove; keep them visible while connected. */
export type SessionWarning =
  | "superuser"
  | "can-signal-backends"
  | "can-write-all-data"
  | "dblink-installed"
  | "postgres-fdw-installed";

export interface SessionInfo {
  connectionId: string;
  mode: SessionMode;
  serverVersion: string;
  /** TLS is required for every non-loopback host. */
  encrypted: boolean;
  warnings: SessionWarning[];
  /** RFC 3339 end of the current production write unlock (ADR-0016), or null. */
  unlockedUntil: string | null;
  /** The SSH bastion this session goes through (ADR-0028), null for a direct connection. */
  tunnel?: string | null;
}

/** Mirrors `UNLOCK_MINUTES` in src-tauri/src/db/mod.rs. */
export const UNLOCK_MINUTES = [5, 10, 30] as const;

export interface Column {
  name: string;
  type: string;
  /** Source table and column number for plain table columns (protocol row description); null otherwise. */
  tableOid?: number | null;
  columnId?: number | null;
}

/** int8, numeric and money arrive as strings; unsupported types as "<typename>". */
export type CellValue = null | boolean | number | string | CellValue[];

/** Mirrors `MAX_ROW_LIMIT` in src-tauri/src/db/mod.rs. */
export const MAX_ROW_LIMIT = 100_000;
export const ROW_LIMITS = [100, 1000, 10_000, MAX_ROW_LIMIT] as const;

export interface QueryResult {
  statement: Statement;
  columns: Column[];
  rows: CellValue[][];
  truncated: boolean;
  rowsAffected: number | null;
  durationMs: number;
}

// Mirrors src-tauri/src/db/metadata.rs.
export type RelationKind = "table" | "partitioned-table" | "view" | "materialized-view" | "foreign-table" | "sequence";

export interface Relation {
  oid: number;
  schema: string;
  name: string;
  kind: RelationKind;
  /** Planner estimate; null if the table was never analyzed. */
  estimatedRows: number | null;
  comment: string | null;
}

export interface DbFunction {
  oid: number;
  schema: string;
  name: string;
  arguments: string;
  kind: "function" | "procedure" | "aggregate" | "window";
}

export interface SchemaTree {
  schemas: string[];
  relations: Relation[];
  functions: DbFunction[];
}

export interface ColumnInfo {
  name: string;
  type: string;
  notNull: boolean;
  primaryKey: boolean;
  foreignKey: boolean;
  default: string | null;
  comment: string | null;
}

// Mirrors src-tauri/src/db/reread.rs (ADR-0027).
export interface ExportSummary {
  path: string;
  bytes: number;
  /** Exact for JSON; null for CSV / TSV. */
  rows: number | null;
}

// Mirrors src-tauri/src/db/edit.rs (ADR-0026).
export interface EditTarget {
  oid: number;
  schema: string;
  name: string;
  primaryKey: number[];
  columns: {
    id: number; name: string; type: string; notNull: boolean; hasDefault: boolean; identityAlways: boolean; generated: boolean; exact: boolean;
    /** How an update checks the loaded value: "exact", "text", or null (no conflict check for this type). */
    comparable: "exact" | "text" | null;
  }[];
  /** "not-a-table" | "no-primary-key" | "key-type", or null when editable. */
  problem: string | null;
}

/** A cell by column number, as PostgreSQL text input (null = NULL). */
export interface Field {
  column: number;
  value: string | null;
}

export type Edit =
  | { op: "update"; key: Field[]; set: Field[]; original: Field[] }
  | { op: "delete"; key: Field[] }
  | { op: "insert"; values: Field[] };

export interface EditBatch {
  table: number;
  edits: Edit[];
  /** Column numbers to send back for updated and inserted rows. */
  returning: number[];
  /** The previewed statements; if what would run differs, nothing runs. */
  expected?: string[];
}

export interface ApplyResult {
  rows: (CellValue[] | null)[];
  statements: string[];
}

// Mirrors src-tauri/src/db/estimate.rs (ADR-0024).
export interface Estimate {
  /** Planner estimate of the rows a write would touch; null with a reason when there is none. */
  rows: number | null;
  reason: "not-a-dml" | "open-transaction" | "unavailable" | null;
  /** The server's message for "unavailable". */
  detail: string | null;
}

// Mirrors src-tauri/src/db/structure.rs (ADR-0019).
export interface ColumnDetail extends ColumnInfo {
  identity: "always" | "by-default" | null;
  generated: "stored" | "virtual" | null;
  /** Only when it differs from the type's default. */
  collation: string | null;
}

export interface ConstraintInfo {
  name: string;
  kind: "primary-key" | "unique" | "foreign-key" | "check" | "exclusion";
  definition: string;
}

export interface IndexInfo {
  name: string;
  definition: string;
  method: string;
  unique: boolean;
  primary: boolean;
  /** Backs a primary key, unique or exclusion constraint. */
  constraint: boolean;
}

export interface RelationDetails {
  oid: number;
  schema: string;
  name: string;
  kind: RelationKind;
  comment: string | null;
  columns: ColumnDetail[];
  constraints: ConstraintInfo[];
  indexes: IndexInfo[];
  /** Foreign keys in other tables pointing here; `from` is the qualified table name. */
  referencedBy: { name: string; from: string; definition: string }[];
  triggers: { name: string; definition: string; enabled: boolean }[];
  /** Generated, not dumped: no ownership, grants, storage parameters, policies or partitions. */
  ddl: string;
}

// Mirrors src-tauri/src/db/graph.rs (ADR-0020).
export interface GraphTable {
  oid: number;
  name: string;
  kind: RelationKind;
  columns: { name: string; type: string; notNull: boolean; primaryKey: boolean; foreignKey: boolean }[];
}

export interface GraphEnd {
  oid: number;
  schema: string;
  table: string;
  columns: string[];
}

export interface SchemaGraph {
  schema: string;
  tables: GraphTable[];
  /** Every foreign key that starts or ends in the schema; the other end may be in another schema. */
  foreignKeys: { oid: number; name: string; from: GraphEnd; to: GraphEnd }[];
}

// Mirrors src-tauri/src/db/health.rs (ADR-0021). Times are Unix seconds.
export interface DatabaseHealth {
  name: string;
  xidAge: number;
  mxidAge: number;
  freezeMaxAge: number;
  multixactFreezeMaxAge: number;
  autovacuum: boolean;
  inRecovery: boolean;
  serverStarted: number | null;
  statsReset: number | null;
  /** The role can see every session's details (pg_read_all_stats / pg_monitor). */
  fullVisibility: boolean;
}

export interface TableHealth {
  oid: number;
  schema: string;
  name: string;
  estimatedRows: number;
  estimatedBytes: number;
  liveRows: number;
  deadRows: number;
  modifiedSinceAnalyze: number;
  lastVacuum: number | null;
  lastAutovacuum: number | null;
  lastAnalyze: number | null;
  lastAutoanalyze: number | null;
  vacuumCount: number;
  autovacuumCount: number;
  analyzeCount: number;
  autoanalyzeCount: number;
  xidAge: number;
  mxidAge: number;
  vacuumThreshold: number;
  analyzeThreshold: number;
  autovacuumEnabled: boolean;
}

export interface VacuumProgress {
  pid: number;
  table: string | null;
  phase: string;
  heapBlocksTotal: number;
  heapBlocksScanned: number;
  heapBlocksVacuumed: number;
  indexPasses: number;
  autovacuum: boolean;
  runningSeconds: number | null;
}

export interface XminHolder {
  kind: "session" | "prepared" | "slot";
  id: string;
  age: number;
  state: string | null;
  user: string | null;
  application: string | null;
  since: number | null;
}

export interface Health {
  database: DatabaseHealth;
  tables: TableHealth[];
  vacuums: VacuumProgress[];
  xminHolders: XminHolder[];
}

// Mirrors src-tauri/src/history/saved.rs (ADR-0022).
export interface SavedQuery {
  id: string;
  name: string;
  /** "" for the top level; "/" nests. */
  folder: string;
  description: string | null;
  sql: string;
  /** A label (read / write / ddl / mixed …) worked out when saving; running checks everything again. */
  kind: string | null;
  connectionId: string | null;
  created: string;
  updated: string;
}

export interface SavedQueryInput {
  /** null creates a new one. */
  id: string | null;
  name: string;
  folder: string;
  description: string | null;
  sql: string;
  kind: string | null;
  connectionId: string | null;
}

// Mirrors src-tauri/src/history.rs (ADR-0018).
export type HistoryOutcome = "ok" | "error" | "blocked" | "cancelled";

export interface HistoryEntry {
  id: number;
  /** RFC 3339, UTC, of the latest run. */
  at: string;
  connectionId: string;
  /** As it was when the statement ran; the connection may have changed or been deleted since. */
  connectionName: string;
  env: Environment;
  database: string;
  /** null: withheld, because it could not be masked safely. */
  sql: string | null;
  /** Literals replaced by $n and comments dropped (staging, prod, secret-bearing statements). */
  masked: boolean;
  truncated: boolean;
  kind: StatementKind | null;
  outcome: HistoryOutcome;
  errorCode: ApiErrorCode | null;
  sqlstate: string | null;
  /** Only for unmasked entries. */
  error: string | null;
  rows: number | null;
  durationMs: number | null;
  /** Consecutive identical runs folded into one entry. */
  runs: number;
  /** `mcp` when the MCP server for Claude Code ran it (ADR-0034), `ask` when the Ask panel's model did (ADR-0035). */
  source: "console" | "mcp" | "ask";
}

export interface HistoryQuery {
  search?: string;
  connectionId?: string;
  /** Entries older than this id (paging). */
  before?: number;
  limit?: number;
}

/** One line of the audit log (src-tauri/src/audit.rs), as written. */
export type AuditRecord = {
  at: string;
  connection_id: string;
  connection: string;
  env: Environment;
  host: string;
  port: number;
  database: string;
  user: string;
} & (
  | { event: "unlock"; minutes: number; reason: string }
  | { event: "lock" }
  | { event: "expired" }
  | { event: "write"; statement: string; kind: StatementKind; truncated: boolean; redacted: boolean }
  | { event: "ai-access"; from: AiAccess; to: AiAccess }
  | { event: "ai-provider"; from: string | null; to: string }
  | { event: "ai-provider-confirmed"; provider: string }
  | { event: "write-result"; outcome: "committed" | "failed" | "unknown"; rows_affected: number | null; error: string | null }
);

/** A line that could not be parsed (e.g. cut off by a crash) arrives as `{ event: "unreadable" }`. */
export type AuditLine = AuditRecord | { event: "unreadable" };

/** What a model is doing with a connection, for the Explorer. Display only. */
export interface AiActivity {
  connectionId: string;
  /** The Ask panel is writing an answer about it right now. */
  asking: boolean;
  /** When the MCP server for Claude Code last ran a query on it (from History); its schema lookups do not show. */
  lastMcp: string | null;
}

/** Where the Ask panel sends questions (ADR-0035). The API key is never part of it. */
export interface ProviderSettings {
  /** `claude-code`: the Claude Code installed on this machine, with its own sign-in and no API key (ADR-0036). */
  provider: "claude-code" | "anthropic";
  model: string;
  /** Base URL of a gateway in front of the provider; empty for the provider's own. */
  endpoint?: string | null;
}

export interface AskSettings extends ProviderSettings {
  /** The address requests go to. */
  baseUrl: string;
  /** A key is stored for exactly this provider and endpoint; always true for Claude Code, which needs none. */
  hasKey: boolean;
}

export type AskAction = "generate" | "explain" | "fix";

export interface AskRequest {
  /** Chosen by the caller, for `cancelAsk`. */
  id: string;
  connectionId: string;
  action: AskAction;
  /** The question (generate), or the statement (explain, fix). */
  text: string;
  /** The error the statement failed with (fix). */
  error?: string | null;
  /** The connection's name, typed to let the current provider see a protected connection. */
  confirmation?: string | null;
}

export type AskEvent =
  | { type: "text"; text: string }
  /** A tool the model called, after it ran; `error` is what the model was told when it failed. */
  | { type: "tool"; name: string; input: Record<string, unknown>; error: string | null };

export type ApiErrorCode =
  | "io"
  | "invalid_workspace"
  | "invalid"
  | "keychain"
  | "audit"
  | "history"
  | "tunnel"
  | "proxy"
  | "commit_unknown"
  | "not_connected"
  | "read_only_violation"
  | "parse_error"
  | "multiple_statements"
  | "empty_query"
  | "cancelled"
  | "unsafe_session"
  | "volatile_function"
  | "confirmation_required"
  | "db";

export interface ApiError {
  code: ApiErrorCode;
  message: string;
  /** db errors */
  sqlstate?: string | null;
  position?: number | null;
  /** read_only_violation */
  kind?: StatementKind;
  start?: number;
  end?: number;
}

export interface Api {
  getWorkspace(): Promise<Workspace>;
  upsertGroup(group: Group): Promise<Workspace>;
  /**
   * Rejects with `confirmation_required` when leaving prod, turning read-only off, or renaming /
   * re-pointing (host, port, user, database) a prod or read-only connection. `password` is stored in
   * the keychain in the same call; when the target changes without one, the old password is removed.
   */
  upsertConnection(connection: Connection, password: string | null): Promise<Workspace>;
  /** The only way to make those changes; `confirmation` must be the connection's current name. */
  confirmConnectionChange(connection: Connection, confirmation: string, password: string | null): Promise<Workspace>;
  /** Also closes its session and removes its keychain password. Prod / read-only need `confirmation` = name. */
  deleteConnection(connectionId: string, confirmation: string | null): Promise<Workspace>;
  /** Only empty groups (no subgroups, no connections). */
  deleteGroup(groupId: string): Promise<Workspace>;
  /** Stores the password in the OS keychain; `null` removes it. */
  setPassword(connectionId: string, password: string | null): Promise<void>;
  /** Connects with unsaved settings and disconnects. `null` reuses the stored password if the target is unchanged. */
  testConnection(connection: Connection, password: string | null): Promise<SessionInfo>;
  connect(connectionId: string): Promise<SessionInfo>;
  disconnect(connectionId: string): Promise<void>;
  /**
   * At most `rowLimit` rows (default 1000, capped at MAX_ROW_LIMIT by the backend). `confirmation` (the
   * database name) is required for a write on an unlocked production session.
   */
  executeQuery(connectionId: string, sql: string, rowLimit?: number, confirmation?: string): Promise<QueryResult>;
  /** Production only: reason required, `confirmation` = database name, minutes from UNLOCK_MINUTES. */
  unlockWrites(connectionId: string, minutes: number, reason: string, confirmation: string): Promise<SessionInfo>;
  lockWrites(connectionId: string): Promise<SessionInfo>;
  cancelQuery(connectionId: string): Promise<void>;
  editTarget(connectionId: string, table: number): Promise<EditTarget>;
  /** The statements an edit batch would run, with literals; runs nothing. */
  previewEdits(connectionId: string, batch: EditBatch): Promise<string[]>;
  /** One transaction; production only while unlocked, with `confirmation` = database name. */
  applyEdits(connectionId: string, batch: EditBatch, confirmation?: string): Promise<ApplyResult>;
  /** Plans (never runs) one INSERT / UPDATE / DELETE / MERGE and returns the planner's row estimate. */
  estimateRows(connectionId: string, sql: string): Promise<Estimate>;
  /** Classified by the engine's own parser. Pass the connection's `engine` (undefined only for a connection saved before ADR-0032: PostgreSQL). */
  classifySql(sql: string, engine: Engine | undefined): Promise<Statement[]>;
  /** The supported engines and their optional features (ADR-0032). */
  listEngines(): Promise<EngineInfo[]>;
  /** Needs an open session (`connect`). */
  listSchema(connectionId: string): Promise<SchemaTree>;
  listColumns(connectionId: string, relation: number): Promise<ColumnInfo[]>;
  /** Wraparound, table maintenance, running vacuums and xmin holders (read-only statistics). */
  databaseHealth(connectionId: string): Promise<Health>;
  /** Tables, columns and foreign keys of one schema, for the ER diagram. */
  schemaGraph(connectionId: string, schema: string): Promise<SchemaGraph>;
  /** Structure and generated DDL of one relation (read-only catalog queries). */
  describeRelation(connectionId: string, relation: number): Promise<RelationDetails>;
  /** Newest first; every `executeQuery` call is recorded by the backend (ADR-0018). */
  listHistory(query?: HistoryQuery): Promise<HistoryEntry[]>;
  clearHistory(): Promise<void>;
  /** Rows offset..offset+limit of a SELECT, run again in a read-only transaction (ADR-0027). */
  fetchPage(connectionId: string, sql: string, offset: number, limit: number): Promise<QueryResult>;
  /** Runs a SELECT again (read-only) and streams every row into a file picked in the save dialog; null if cancelled. */
  exportQuery(connectionId: string, sql: string, format: "csv" | "tsv" | "json" | "xlsx", header: boolean, fileName: string): Promise<ExportSummary | null>;
  /** Native file picker for a CA certificate; the chosen path, or null. */
  chooseCertificate(): Promise<string | null>;
  /** Opens the native save dialog and writes `contents` there (0600); the saved path, or null if cancelled. */
  exportToFile(fileName: string, contents: string): Promise<string | null>;
  /** The loaded rows as an XLSX workbook, written by the backend through the same save dialog (ADR-0030). */
  exportXlsx(fileName: string, columns: Column[], rows: CellValue[][]): Promise<string | null>;
  listSavedQueries(): Promise<SavedQuery[]>;
  /** Creates or updates; names are unique per folder. Never runs anything. */
  saveQuery(query: SavedQueryInput): Promise<SavedQuery>;
  deleteSavedQuery(id: string): Promise<void>;
  /** The newest audit events, newest first (default 500). */
  readAuditLog(limit?: number): Promise<AuditLine[]>;
  getAskSettings(): Promise<AskSettings>;
  /**
   * Saves the provider and, in the same call, the API key for it (keychain only). A changed provider
   * or endpoint is audited, and without `apiKey` the stored key is removed rather than sent there.
   */
  setAskSettings(settings: ProviderSettings, apiKey: string | null): Promise<AskSettings>;
  deleteAskApiKey(): Promise<AskSettings>;
  /**
   * Asks the model about one connection; the answer streams to `onEvent`. Needs AI access on the
   * connection; rejects with `confirmation_required` on the first use of a provider on a protected
   * one. Nothing in the answer is run.
   */
  ask(request: AskRequest, onEvent: (event: AskEvent) => void): Promise<void>;
  cancelAsk(id: string): Promise<void>;
  /** Connections a model is using or used recently; connections with nothing to say are left out. */
  getAiActivity(): Promise<AiActivity[]>;
}
