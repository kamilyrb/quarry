//! Tauri commands. The frontend reaches the backend only through these (ADR-0002).

use tauri::State;

use crate::classifier::{self, Statement};
use crate::db::{QueryResult, Session, SessionInfo, Sessions};
use crate::domain::{Connection, Group, Workspace};
use crate::error::{AppError, AppResult};
use crate::secrets::SecretStore;
use crate::workspace::WorkspaceStore;

#[tauri::command]
pub fn get_workspace(store: State<'_, WorkspaceStore>) -> AppResult<Workspace> {
    store.load()
}

#[tauri::command]
pub fn upsert_group(store: State<'_, WorkspaceStore>, group: Group) -> AppResult<Workspace> {
    store.upsert_group(group)
}

/// Saving a connection closes its open session, so a session never keeps an outdated mode.
#[tauri::command]
pub async fn upsert_connection(
    store: State<'_, WorkspaceStore>,
    sessions: State<'_, Sessions>,
    connection: Connection,
) -> AppResult<Workspace> {
    let id = connection.id.clone();
    let ws = store.upsert_connection(connection)?;
    sessions.close(&id).await;
    Ok(ws)
}

/// Protected changes (leaving prod, turning read-only off, renaming or re-pointing a protected
/// connection); `confirmation` must be the connection's current name.
#[tauri::command]
pub async fn confirm_connection_change(
    store: State<'_, WorkspaceStore>,
    sessions: State<'_, Sessions>,
    connection: Connection,
    confirmation: String,
) -> AppResult<Workspace> {
    let id = connection.id.clone();
    let ws = store.confirm_connection_change(connection, &confirmation)?;
    sessions.close(&id).await;
    Ok(ws)
}

type Secrets = Box<dyn SecretStore>;

/// Stores (or with `None`, removes) the connection's password in the OS keychain.
#[tauri::command]
pub fn set_password(
    store: State<'_, WorkspaceStore>,
    secrets: State<'_, Secrets>,
    connection_id: String,
    password: Option<String>,
) -> AppResult<()> {
    store.connection(&connection_id)?;
    match password {
        Some(p) => secrets.set(&connection_id, &p),
        None => secrets.delete(&connection_id),
    }
}

/// Opens a session. The read-only mode comes from the stored connection, never from the caller.
#[tauri::command]
pub async fn connect(
    store: State<'_, WorkspaceStore>,
    secrets: State<'_, Secrets>,
    sessions: State<'_, Sessions>,
    connection_id: String,
) -> AppResult<SessionInfo> {
    let generation = sessions.generation(&connection_id).await;
    let conn = store.connection(&connection_id)?;
    let password = secrets.get(&connection_id)?;
    let session = Session::connect(&conn, password.as_deref()).await?;
    let info = session.info(&connection_id);
    sessions.insert(connection_id, generation, session).await?;
    Ok(info)
}

#[tauri::command]
pub async fn disconnect(sessions: State<'_, Sessions>, connection_id: String) -> AppResult<()> {
    sessions.close(&connection_id).await;
    Ok(())
}

#[tauri::command]
pub async fn execute_query(
    sessions: State<'_, Sessions>,
    connection_id: String,
    sql: String,
) -> AppResult<QueryResult> {
    sessions.get(&connection_id).await?.execute(&sql).await
}

#[tauri::command]
pub async fn cancel_query(sessions: State<'_, Sessions>, connection_id: String) -> AppResult<()> {
    sessions.get(&connection_id).await?.cancel().await
}

/// For editor warnings (risk flags, statement kinds). Enforcement happens again in `execute_query`.
#[tauri::command]
pub fn classify_sql(sql: String) -> AppResult<Vec<Statement>> {
    classifier::classify(&sql).map_err(|classifier::ClassifyError::Parse(m)| AppError::Parse(m))
}
