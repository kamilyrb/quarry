//! MCP server for Claude Code (ADR-0034), run as the `quarry-mcp` binary over stdio. It reads the
//! app's workspace and keychain but never writes them, and every query goes through the read-only
//! session layers (ADR-0011), whatever the connection's environment. Nothing may print to stdout:
//! that is the protocol channel.
//!
//! [`Tools`] holds the tools and every rule about them; the in-app Ask panel gives the same ones to
//! its model (ADR-0035), so a check added here applies to both.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{Implementation, ServerCapabilities, ServerConfig};
use rmcp::{ServerHandler, ServiceExt, schemars, tool, tool_handler, tool_router};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::Mutex;

use crate::db::ExecOptions;
use crate::domain::{AI_GRANT_SECRET, AiAccess, AiGrant, Connection, ai_grant_key};
use crate::driver::{Capability, Driver, Session};
use crate::error::{AppError, AppResult};
use crate::history::History;
use crate::secrets::{Keychain, SecretStore};
use crate::workspace::WorkspaceStore;

/// Must match `identifier` in tauri.conf.json: the app keeps its files under it.
const IDENTIFIER: &str = "io.github.kamilyrb.quarry";
const DEFAULT_LIMIT: usize = 100;
const MAX_SEARCH_RESULTS: usize = 50;

/// A session and the stored connection and grant it was opened for.
type OpenSession = ((Connection, AiGrant), Arc<Session>);

/// A stored connection whose AI access the keychain confirms, and what connecting to it needs.
pub(crate) struct Granted {
    pub conn: Connection,
    pub grant: AiGrant,
    password: String,
    ssh: Option<String>,
}

/// The read-only tools a model gets, and the rules they follow: the connection's stored access
/// level, the grant sealed in the keychain, an always read-only session, no server files, and a
/// history entry per query.
pub(crate) struct Tools {
    store: WorkspaceStore,
    history: History,
    secrets: Arc<dyn SecretStore>,
    /// Open sessions with the connection they were opened for; a changed connection reconnects.
    sessions: Mutex<HashMap<String, OpenSession>>,
}

#[derive(Clone)]
pub struct QuarryMcp {
    tools: Arc<Tools>,
    /// The one connection this server may use: the Ask panel's Claude Code answers about the
    /// tab's connection, not about every connection with AI access (ADR-0036). `None` is all.
    only: Option<String>,
    tool_router: ToolRouter<Self>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct SearchArgs {
    /// Connection id from list_connections.
    pub connection: String,
    /// Case-insensitive text to find in schema, table, view and column names and comments.
    pub text: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct DescribeArgs {
    pub connection: String,
    pub schema: String,
    pub table: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct QueryArgs {
    pub connection: String,
    /// One read-only statement (SELECT, WITH … SELECT, VALUES, TABLE, SHOW, EXPLAIN).
    pub sql: String,
    /// Rows to return; default 100.
    pub limit: Option<u32>,
}

#[tool_router(router = tool_router)]
impl QuarryMcp {
    #[cfg(test)]
    fn new(store: WorkspaceStore, history: History, secrets: Arc<dyn SecretStore>) -> Self {
        Self::of(Arc::new(Tools::new(store, history, secrets)), None)
    }

    fn of(tools: Arc<Tools>, only: Option<String>) -> Self {
        Self {
            tools,
            only,
            tool_router: Self::tool_router(),
        }
    }

    fn allowed(&self, connection: &str) -> Result<(), String> {
        match &self.only {
            Some(only) if only != connection => Err(
                "this session answers about one connection only; use the id list_connections returns".into(),
            ),
            _ => Ok(()),
        }
    }

    #[tool(
        description = "PostgreSQL connections Quarry lets you use, with their environment (local, dev, staging, prod) and access level: `schema` allows search_schema and describe_table, `read` also allows run_query."
    )]
    async fn list_connections(&self) -> Result<String, String> {
        self.tools
            .list_connections(self.only.as_deref())
            .map_err(text)
    }

    #[tool(
        description = "Find tables and views whose schema, name, comment or column names contain the text. Returns at most 50, with their matching columns and estimated row counts."
    )]
    async fn search_schema(
        &self,
        Parameters(args): Parameters<SearchArgs>,
    ) -> Result<String, String> {
        self.allowed(&args.connection)?;
        self.tools
            .search_schema(&args.connection, &args.text)
            .await
            .map_err(text)
    }

    #[tool(
        description = "Columns (type, nullability, default, comment), constraints, indexes, foreign keys pointing to the table, triggers and a generated DDL of one table or view."
    )]
    async fn describe_table(
        &self,
        Parameters(args): Parameters<DescribeArgs>,
    ) -> Result<String, String> {
        self.allowed(&args.connection)?;
        self.tools
            .describe_table(&args.connection, &args.schema, &args.table)
            .await
            .map_err(text)
    }

    #[tool(
        description = "Run one read-only SQL statement. The session is always read-only, whatever the environment: writes, DDL, locks, side-effect functions and volatile user-defined functions are refused. Returns columns, rows and whether the result was cut at the limit."
    )]
    async fn run_query(&self, Parameters(args): Parameters<QueryArgs>) -> Result<String, String> {
        self.allowed(&args.connection)?;
        self.tools
            .run_query(&args.connection, &args.sql, args.limit)
            .await
            .map_err(text)
    }
}

impl Tools {
    pub(crate) fn new(
        store: WorkspaceStore,
        history: History,
        secrets: Arc<dyn SecretStore>,
    ) -> Self {
        Self {
            store,
            history,
            secrets,
            sessions: Mutex::default(),
        }
    }

    pub(crate) fn list_connections(&self, only: Option<&str>) -> AppResult<String> {
        let ws = self.store.load()?;
        let list: Vec<Value> = ws
            .connections
            .iter()
            .filter(|c| c.ai_access != AiAccess::Off)
            .filter(|c| only.is_none_or(|only| only == c.id))
            .map(|c| {
                json!({
                    "id": c.id,
                    "name": c.name,
                    "env": c.env,
                    "database": c.database,
                    "access": c.ai_access,
                })
            })
            .collect();
        Ok(Value::Array(list).to_string())
    }

    pub(crate) async fn search_schema(&self, connection: &str, text: &str) -> AppResult<String> {
        let session = self.session(connection, AiAccess::Schema).await?;
        Ok(search(&session, text).await?.to_string())
    }

    pub(crate) async fn describe_table(
        &self,
        connection: &str,
        schema: &str,
        table: &str,
    ) -> AppResult<String> {
        let session = self.session(connection, AiAccess::Schema).await?;
        let tree = session.schema_tree().await?;
        let relation = tree
            .relations
            .iter()
            .find(|r| r.schema == schema && r.name == table)
            .ok_or_else(|| AppError::Invalid(format!("no table or view {schema}.{table}")))?;
        let details = session
            .postgres(Capability::Structure)?
            .relation_details(relation.oid)
            .await?;
        Ok(serde_json::to_string(&details)?)
    }

    pub(crate) async fn run_query(
        &self,
        connection: &str,
        sql: &str,
        limit: Option<u32>,
    ) -> AppResult<String> {
        let mut session = self.session(connection, AiAccess::Read).await?;
        refuse_server_files(session.connection(), sql)?;
        let opts = || ExecOptions {
            limit: Some(limit.map_or(DEFAULT_LIMIT, |n| n as usize)),
            ..Default::default()
        };
        let mut result = session.execute_with(sql, opts()).await;
        // A session kept between calls can die meanwhile (idle timeout, sleep, the proxy's login
        // ran out). Nothing reopens it, so drop it and run the read once more on a fresh one; a
        // failure to connect then says why.
        let lost = match &result {
            Err(AppError::NotConnected) => true,
            Err(AppError::Db { sqlstate: None, .. }) => session.is_lost().await,
            _ => false,
        };
        if lost {
            self.sessions.lock().await.remove(connection);
            session = self.session(connection, AiAccess::Read).await?;
            result = session.execute_with(sql, opts()).await;
        }
        self.history
            .record_quietly(session.connection(), sql, &result);
        let r = result?;
        Ok(json!({
            "columns": r.columns.iter().map(|c| json!({"name": c.name, "type": c.type_name})).collect::<Vec<_>>(),
            "rows": r.rows,
            "rowCount": r.rows.len(),
            "truncated": r.truncated,
        })
        .to_string())
    }

    /// Stops the statement a tool is running on the connection, if any.
    pub(crate) async fn cancel(&self, id: &str) {
        let open = self.sessions.lock().await.get(id).map(|(_, s)| s.clone());
        if let Some(session) = open {
            let _ = session.cancel().await;
        }
    }

    /// The stored connection, if its access level allows `needed` and the keychain confirms the
    /// app granted it as it is now. Connects to nothing.
    pub(crate) fn granted(&self, id: &str, needed: AiAccess) -> AppResult<Granted> {
        // Read again on every call: a level lowered in the app applies at once.
        let conn = self.store.connection(id)?;
        if conn.ai_access < needed {
            return Err(AppError::Invalid(format!(
                "Quarry does not allow this for '{}' (AI access: {}); it can be changed in the connection's settings",
                conn.name,
                serde_json::to_value(conn.ai_access)?
                    .as_str()
                    .unwrap_or_default()
            )));
        }
        // The file can be edited by anything running as the user, Claude Code included: only what
        // the app granted in the keychain counts, so a raised level, another host or another bastion
        // is refused and the password never goes to a server the app did not save.
        let ssh = self.store.inherited_ssh(&conn.group)?;
        let grant = conn.ai_grant(ssh.as_deref());
        let refused = || {
            AppError::Invalid(format!(
                "'{}' is not granted AI access as it is now; open its settings in Quarry and save it (with its password)",
                conn.name
            ))
        };
        // The item is the grant and the password sealed with the app's key: a program that edited
        // the file can add a keychain item, but cannot make this one without reading the key. The
        // password is read last, so a claim in the file alone never touches it.
        let secret = self.secrets.get(AI_GRANT_SECRET)?.ok_or_else(refused)?;
        let sealed = self.secrets.get(&ai_grant_key(id))?.ok_or_else(refused)?;
        let password = self.secrets.get(id)?.ok_or_else(refused)?;
        if !grant.is_sealed_by(&sealed, &secret, id, &password) {
            return Err(refused());
        }
        Ok(Granted {
            conn,
            grant,
            password,
            ssh,
        })
    }

    /// The connection's session, if [`Self::granted`] allows `needed`. Always read-only.
    async fn session(&self, id: &str, needed: AiAccess) -> AppResult<Arc<Session>> {
        let Granted {
            conn,
            grant,
            password,
            ssh,
        } = self.granted(id, needed)?;
        let key = (conn.clone(), grant);
        if let Some((opened_for, s)) = self.sessions.lock().await.get(id)
            && *opened_for == key
        {
            return Ok(s.clone());
        }
        // Read-only even for local and dev connections: a model never writes (ADR-0034).
        let read_only = Connection {
            read_only: true,
            ..conn
        };
        // Connected without holding the lock: a slow host does not stall the other tools.
        let session =
            Arc::new(Session::connect(&read_only, Some(&password), ssh.as_deref()).await?);
        self.sessions
            .lock()
            .await
            .insert(id.to_string(), (key, session.clone()));
        Ok(session)
    }
}

/// Built-in functions that read the database server's own files or large objects. They are reads,
/// so the read-only layers allow them, but a privileged role would hand the model `pg_hba.conf` or a
/// key file. Matched by name, in any schema; a user function wrapping one is not seen (ADR-0034).
const SERVER_FILE_FUNCTIONS: [&str; 19] = [
    "pg_read_file",
    "pg_read_file_old",
    "pg_hba_file_rules",
    "pg_show_all_file_settings",
    "pg_ident_file_mappings",
    "pg_logdir_ls",
    "pg_read_binary_file",
    "pg_ls_dir",
    "pg_ls_logdir",
    "pg_ls_waldir",
    "pg_ls_tmpdir",
    "pg_ls_archive_statusdir",
    "pg_ls_logicalmapdir",
    "pg_ls_logicalsnapdir",
    "pg_ls_replslotdir",
    "pg_ls_summariesdir",
    "pg_stat_file",
    "pg_current_logfile",
    "lo_get",
];

fn refuse_server_files(conn: &Connection, sql: &str) -> AppResult<()> {
    // Unparseable SQL is refused by the session itself (fail closed); nothing to name here.
    let Ok(statements) = crate::driver::classify(conn.engine, sql) else {
        return Ok(());
    };
    // The views over the same functions name no function in the statement.
    // The catalogs holding password hashes and foreign-server passwords are refused with them.
    const VIEWS: [&str; 8] = [
        "pg_hba_file_rules",
        "pg_file_settings",
        "pg_ident_file_mappings",
        "pg_authid",
        "pg_shadow",
        "pg_user_mapping",
        "pg_user_mappings",
        "pg_subscription",
    ];
    match statements
        .iter()
        .flat_map(|s| s.functions.iter().chain(&s.relations))
        .find(|f| {
            let name = f.to_lowercase();
            SERVER_FILE_FUNCTIONS.contains(&name.as_str()) || VIEWS.contains(&name.as_str())
        }) {
        Some(f) => Err(AppError::Invalid(format!(
            "{f} reads the database server's files or stored credentials and is not available to AI tools"
        ))),
        None => Ok(()),
    }
}

async fn search(session: &Session, text: &str) -> AppResult<Value> {
    let needle = text.trim().to_lowercase();
    if needle.is_empty() {
        return Err(AppError::Invalid("give some text to search for".into()));
    }
    let hit = |s: &str| s.to_lowercase().contains(&needle);
    let tree = session.schema_tree().await?;
    let columns_of = session.postgres(Capability::Diagram)?;
    let mut found = Vec::new();
    for schema in &tree.schemas {
        let graph = columns_of.schema_graph(schema).await?;
        for table in &graph.tables {
            let relation = tree.relations.iter().find(|r| r.oid == table.oid);
            let comment = relation.and_then(|r| r.comment.as_deref());
            let columns: Vec<&str> = table
                .columns
                .iter()
                .filter(|c| hit(&c.name))
                .map(|c| c.name.as_str())
                .collect();
            if hit(schema) || hit(&table.name) || comment.is_some_and(hit) || !columns.is_empty() {
                found.push(json!({
                    "schema": schema,
                    "table": table.name,
                    "kind": table.kind,
                    "estimatedRows": relation.and_then(|r| r.estimated_rows),
                    "comment": comment,
                    "matchingColumns": columns,
                }));
                if found.len() == MAX_SEARCH_RESULTS {
                    return Ok(json!({"results": found, "more": true}));
                }
            }
        }
    }
    Ok(json!({"results": found, "more": false}))
}

fn text(e: AppError) -> String {
    e.to_string()
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for QuarryMcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("quarry", env!("CARGO_PKG_VERSION")))
            .with_instructions(
                "Read-only access to the PostgreSQL databases set up in Quarry. Start with \
             list_connections, find tables with search_schema, check columns and joins with \
             describe_table, then run_query. Mind the env of each connection: prod is production \
             data. Show the user the SQL you ran.",
            )
    }
}

/// The app's own folders, as Tauri resolves them (`app_config_dir`, `app_data_dir`).
fn app_dirs() -> AppResult<(PathBuf, PathBuf)> {
    let missing = || AppError::Invalid("no user config folder on this system".into());
    Ok((
        dirs::config_dir().ok_or_else(missing)?.join(IDENTIFIER),
        dirs::data_dir().ok_or_else(missing)?.join(IDENTIFIER),
    ))
}

/// Serves MCP on stdin / stdout until the client closes it.
pub async fn serve() -> Result<(), Box<dyn std::error::Error>> {
    let (config, data) = app_dirs()?;
    let tools = Tools::new(
        WorkspaceStore::new(&config),
        History::for_mcp(&data),
        Arc::new(Keychain),
    );
    let server = QuarryMcp::of(Arc::new(tools), None)
        .serve(rmcp::transport::stdio())
        .await?;
    server.waiting().await?;
    Ok(())
}

/// Serves the tools for one connection on a stream the app opened, from inside the app: the Ask
/// panel's Claude Code reaches it through `quarry-mcp --connect` (ADR-0036), so the keychain is
/// read by the app alone and the sessions, History and cancel are the app's own.
#[cfg(unix)]
pub(crate) async fn serve_on(tools: Arc<Tools>, only: String, stream: tokio::net::UnixStream) {
    if let Ok(server) = QuarryMcp::of(tools, Some(only))
        .serve(stream.into_split())
        .await
    {
        let _ = server.waiting().await;
    }
}

/// `quarry-mcp --connect <socket>`: stdin and stdout become the app's socket and nothing else is
/// read, not the workspace and not the keychain.
#[cfg(unix)]
pub async fn bridge(socket: &str) -> std::io::Result<()> {
    let (mut from_app, mut to_app) = tokio::net::UnixStream::connect(socket).await?.into_split();
    let (mut stdin, mut stdout) = (tokio::io::stdin(), tokio::io::stdout());
    // Either side closing ends the server.
    tokio::select! {
        r = tokio::io::copy(&mut stdin, &mut to_app) => r.map(drop),
        r = tokio::io::copy(&mut from_app, &mut stdout) => r.map(drop),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{Environment, Group};

    #[test]
    fn identifier_matches_the_app() {
        let conf: Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).expect("tauri.conf.json");
        assert_eq!(conf["identifier"], IDENTIFIER);
    }

    /// Read-only for the MCP server; the test fills it the way the app's saves would.
    #[derive(Default)]
    struct Memory(std::sync::Mutex<HashMap<String, String>>);
    impl SecretStore for Memory {
        fn get(&self, key: &str) -> AppResult<Option<String>> {
            Ok(self.0.lock().unwrap().get(key).cloned())
        }
        fn set(&self, _: &str, _: &str) -> AppResult<()> {
            unreachable!("the MCP server never stores secrets")
        }
        fn delete(&self, _: &str) -> AppResult<()> {
            unreachable!("the MCP server never deletes secrets")
        }
    }
    impl Memory {
        fn put(&self, key: String, value: String) {
            self.0.lock().unwrap().insert(key, value);
        }
        /// What saving `conn` in the app stores: its password and its grant.
        fn granted(&self, conn: &Connection, password: &str) {
            self.put(conn.id.clone(), password.into());
            self.put(AI_GRANT_SECRET.into(), "app-key".into());
            self.put(
                ai_grant_key(&conn.id),
                conn.ai_grant(None).seal("app-key", &conn.id, password),
            );
        }
    }

    fn query(connection: &str, sql: &str) -> Parameters<QueryArgs> {
        Parameters(QueryArgs {
            connection: connection.into(),
            sql: sql.into(),
            limit: None,
        })
    }

    #[tokio::test]
    async fn tools_follow_the_access_level_and_never_write() {
        let Some((base, password)) = crate::db::tests::target() else {
            eprintln!("QUARRY_TEST_PG not set, skipping");
            return;
        };
        let dir = std::env::temp_dir().join(format!("quarry-mcp-{}", uuid::Uuid::new_v4()));
        let store = WorkspaceStore::new(&dir);
        store
            .upsert_group(Group {
                id: "g".into(),
                name: "G".into(),
                icon: "folder".into(),
                parent: None,
                ssh_host: None,
            })
            .unwrap();
        let with = |id: &str, env, ai_access| Connection {
            id: id.into(),
            name: id.into(),
            env,
            ai_access,
            ..base.clone()
        };
        let secrets = Arc::new(Memory::default());
        let prod = with("prod", Environment::Prod, AiAccess::Read);
        store
            .confirm_connection_change(prod.clone(), "prod")
            .unwrap();
        secrets.granted(&prod, &password);
        // A read-write dev connection: the MCP session is read-only anyway.
        for conn in [
            with("dev", Environment::Dev, AiAccess::Read),
            with("schema", Environment::Dev, AiAccess::Schema),
            with("off", Environment::Dev, AiAccess::Off),
            with("ungranted", Environment::Dev, AiAccess::Read),
        ] {
            store.upsert_connection(conn.clone()).unwrap();
            if conn.id != "ungranted" {
                secrets.granted(&conn, &password);
            }
        }
        let mcp = QuarryMcp::new(
            WorkspaceStore::new(&dir),
            History::for_mcp(&dir),
            secrets.clone(),
        );

        let listed: Vec<Value> =
            serde_json::from_str(&mcp.list_connections().await.unwrap()).unwrap();
        let ids: Vec<&str> = listed.iter().map(|c| c["id"].as_str().unwrap()).collect();
        assert_eq!(
            ids,
            ["prod", "dev", "schema", "ungranted"],
            "off is not listed"
        );

        // Started by the Ask panel for one tab: the other connections are not there.
        let bound = QuarryMcp::of(mcp.tools.clone(), Some("dev".into()));
        let listed: Vec<Value> =
            serde_json::from_str(&bound.list_connections().await.unwrap()).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0]["id"], "dev");
        assert!(bound.run_query(query("prod", "SELECT 1")).await.is_err());
        assert!(bound.run_query(query("dev", "SELECT 1")).await.is_ok());

        let found: Value = serde_json::from_str(
            &mcp.search_schema(Parameters(SearchArgs {
                connection: "schema".into(),
                text: "USERS".into(),
            }))
            .await
            .unwrap(),
        )
        .unwrap();
        assert!(
            found["results"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["schema"] == "public" && r["table"] == "users"),
            "{found}"
        );
        let described = mcp
            .describe_table(Parameters(DescribeArgs {
                connection: "schema".into(),
                schema: "public".into(),
                table: "users".into(),
            }))
            .await
            .unwrap();
        assert!(described.contains("\"columns\""));

        let rows: Value = serde_json::from_str(
            &mcp.run_query(query("prod", "SELECT count(*) AS n FROM public.users"))
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(rows["rows"][0][0], json!("2500"));

        // The kept session's connection dies between two calls: the next query still answers.
        let pid: Value = serde_json::from_str(
            &mcp.run_query(query("prod", "SELECT pg_backend_pid()"))
                .await
                .unwrap(),
        )
        .unwrap();
        let (admin, task) = tokio_postgres::connect(
            &std::env::var("QUARRY_TEST_PG").unwrap(),
            tokio_postgres::NoTls,
        )
        .await
        .unwrap();
        tokio::spawn(task);
        let kill = format!(
            "SELECT pg_terminate_backend({})",
            pid["rows"][0][0].to_string().trim_matches('"')
        );
        admin.batch_execute(&kill).await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        mcp.run_query(query("prod", "SELECT 1")).await.unwrap();
        let cut: Value = serde_json::from_str(
            &mcp.run_query(Parameters(QueryArgs {
                limit: Some(3),
                ..query("dev", "SELECT g FROM generate_series(1, 10) g").0
            }))
            .await
            .unwrap(),
        )
        .unwrap();
        assert_eq!(
            (cut["rowCount"].clone(), cut["truncated"].clone()),
            (json!(3), json!(true))
        );

        for (conn, sql) in [
            ("dev", "CREATE TABLE quarry_mcp_x (a int)"),
            ("dev", "DELETE FROM public.users"),
            ("dev", "SELECT nextval('quarry_mcp_missing')"),
            ("dev", "SELECT pg_read_file('/etc/hosts')"),
            ("dev", "SELECT * FROM pg_catalog.PG_LS_DIR('.') d"),
            ("dev", "SELECT (SELECT pg_stat_file('postgresql.conf'))"),
            ("dev", "SELECT * FROM pg_hba_file_rules()"),
            ("dev", "TABLE pg_catalog.pg_hba_file_rules"),
            ("dev", "SELECT name FROM \"pg_file_settings\" s"),
            ("dev", "SELECT usename, passwd FROM pg_shadow"),
            ("dev", "SELECT rolpassword FROM pg_catalog.pg_authid"),
            ("dev", "SELECT * FROM pg_user_mappings"),
            ("dev", "SET default_transaction_read_only = off"),
            ("prod", "SELECT 1; DELETE FROM public.users"),
            ("schema", "SELECT 1"),
            ("off", "SELECT 1"),
            ("missing", "SELECT 1"),
            ("ungranted", "SELECT 1"),
        ] {
            assert!(
                mcp.run_query(query(conn, sql)).await.is_err(),
                "{conn}: {sql}"
            );
        }
        assert!(
            mcp.search_schema(Parameters(SearchArgs {
                connection: "off".into(),
                text: "users".into(),
            }))
            .await
            .is_err()
        );
        // A keychain item made without the password (creating one needs no approval) grants nothing.
        let forged = with("ungranted", Environment::Dev, AiAccess::Read);
        secrets.put(forged.id.clone(), password.clone());
        secrets.put(
            ai_grant_key("ungranted"),
            serde_json::to_string(&forged.ai_grant(None)).unwrap(),
        );
        assert!(mcp.run_query(query("ungranted", "SELECT 1")).await.is_err());
        secrets.put(
            ai_grant_key("ungranted"),
            forged
                .ai_grant(None)
                .seal("guessed-key", "ungranted", &password),
        );
        assert!(mcp.run_query(query("ungranted", "SELECT 1")).await.is_err());
        // A level lowered in the app applies to the next call, without a restart.
        store
            .upsert_connection(with("dev", Environment::Dev, AiAccess::Schema))
            .unwrap();
        assert!(mcp.run_query(query("dev", "SELECT 1")).await.is_err());
        // Editing the file behind the app's back (as Claude Code could) is refused: a raised level,
        // or the same id pointed at another server with the stored password.
        let raised = with("schema", Environment::Dev, AiAccess::Read);
        store.upsert_connection(raised).unwrap();
        assert!(mcp.run_query(query("schema", "SELECT 1")).await.is_err());
        let moved = Connection {
            port: base.port + 1,
            ..prod.clone()
        };
        let mut ws = store.load().unwrap();
        *ws.connections.iter_mut().find(|c| c.id == "prod").unwrap() = moved;
        store.save(&ws).unwrap();
        let err = mcp.run_query(query("prod", "SELECT 1")).await.unwrap_err();
        assert!(err.contains("not granted"), "{err}");

        let history = History::new(&dir).list(None, None, None, None).unwrap();
        assert!(!history.is_empty() && history.iter().all(|e| e.source == "mcp"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
