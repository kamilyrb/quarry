//! Tauri commands. The frontend reaches the backend only through these (ADR-0002).

use tauri::State;

use crate::domain::{Connection, Group, Workspace};
use crate::error::AppResult;
use crate::workspace::WorkspaceStore;

#[tauri::command]
pub fn get_workspace(store: State<'_, WorkspaceStore>) -> AppResult<Workspace> {
    store.load()
}

#[tauri::command]
pub fn upsert_group(store: State<'_, WorkspaceStore>, group: Group) -> AppResult<Workspace> {
    store.upsert_group(group)
}

#[tauri::command]
pub fn upsert_connection(
    store: State<'_, WorkspaceStore>,
    connection: Connection,
) -> AppResult<Workspace> {
    store.upsert_connection(connection)
}
