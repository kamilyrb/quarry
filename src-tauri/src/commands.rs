//! Tauri commands. The frontend reaches the backend only through these (ADR-0002).

use std::sync::Arc;
use std::time::Duration;

use tauri::State;

use crate::ask::{Anthropic, Ask, AskEvent, AskRequest, AskSettings, ProviderSettings};
use crate::audit::{AuditEvent, AuditLog};
use crate::classifier::{ClassifyError, Statement};
use crate::db::{
    ApplyResult, ColumnInfo, EditBatch, EditTarget, Estimate, ExecOptions, ExportFormat,
    ExportSummary, Health, QueryResult, RelationDetails, SchemaGraph, SchemaTree, SessionInfo,
};
use crate::domain::{
    AI_GRANT_SECRET, AiAccess, Connection, Engine, Group, Workspace, ai_grant_key,
};
use crate::driver::{self, Capability, Driver, EngineInfo, Session, Sessions};
use crate::error::{AppError, AppResult};
use crate::history::{History, HistoryEntry, SavedQuery, SavedQueryInput};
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

/// Saves a connection and, in the same call, its password. Saving closes its open session, so a
/// session never keeps an outdated mode. Refuses protected changes; see [`confirm_connection_change`].
#[tauri::command]
pub async fn upsert_connection(
    store: State<'_, WorkspaceStore>,
    secrets: State<'_, Secrets>,
    sessions: State<'_, Sessions>,
    audit: State<'_, Arc<AuditLog>>,
    history: State<'_, History>,
    connection: Connection,
    password: Option<String>,
) -> AppResult<Workspace> {
    let saved = connection.clone();
    record_ai_access(&store, &**secrets, &audit, &connection, None)?;
    let (ws, closed) =
        save_connection(&store, &**secrets, &sessions, connection, None, password).await?;
    record_end_of_unlock(&audit, closed);
    remask_history(&history, &saved);
    Ok(ws)
}

/// Protected changes (leaving prod, turning read-only off, renaming or re-pointing a protected
/// connection); `confirmation` must be the connection's current name.
#[tauri::command]
#[allow(clippy::too_many_arguments)] // Tauri injects each managed state as its own argument.
pub async fn confirm_connection_change(
    store: State<'_, WorkspaceStore>,
    secrets: State<'_, Secrets>,
    sessions: State<'_, Sessions>,
    audit: State<'_, Arc<AuditLog>>,
    history: State<'_, History>,
    connection: Connection,
    confirmation: String,
    password: Option<String>,
) -> AppResult<Workspace> {
    let saved = connection.clone();
    record_ai_access(&store, &**secrets, &audit, &connection, Some(&confirmation))?;
    let (ws, closed) = save_connection(
        &store,
        &**secrets,
        &sessions,
        connection,
        Some(&confirmation),
        password,
    )
    .await?;
    record_end_of_unlock(&audit, closed);
    remask_history(&history, &saved);
    Ok(ws)
}

/// A change of AI access is recorded before it is saved, and refused if it cannot be (ADR-0034); a
/// save the typed name would refuse is not recorded.
fn record_ai_access(
    store: &WorkspaceStore,
    secrets: &dyn SecretStore,
    audit: &AuditLog,
    next: &Connection,
    confirmation: Option<&str>,
) -> AppResult<()> {
    let (from, raised, refused) = match store.connection(&next.id) {
        Ok(p) => {
            let unconfirmed = unconfirmed_raise(store, secrets, &p, next);
            let p = as_granted(store, secrets, p);
            (
                p.ai_access,
                p.ai_exposure_raised(next),
                (unconfirmed || p.needs_confirmation_to_change_to(next))
                    && confirmation != Some(p.name.as_str()),
            )
        }
        Err(_) => (
            AiAccess::Off,
            false,
            next.creation_needs_confirmation() && confirmation != Some(next.name.as_str()),
        ),
    };
    if (from == next.ai_access && !raised) || refused {
        return Ok(());
    }
    audit.record(
        next,
        AuditEvent::AiAccess {
            from,
            to: next.ai_access,
        },
    )
}

/// The MCP server only uses a connection whose file still matches this keychain item (ADR-0034):
/// the grant sealed with the connection's password. Written on every save and password change, so a
/// changed target, bastion or password needs the app; removed when access is off or no password is
/// stored (the MCP server cannot connect without one anyway).
fn store_ai_grant(
    store: &WorkspaceStore,
    secrets: &dyn SecretStore,
    conn: &Connection,
) -> AppResult<()> {
    if conn.ai_access == AiAccess::Off {
        return revoke_ai_grant(secrets, &conn.id);
    }
    let Some(password) = secrets.get(&conn.id)? else {
        return revoke_ai_grant(secrets, &conn.id);
    };
    let secret = crate::secrets::app_seal_key(secrets)?;
    let ssh = store.inherited_ssh(&conn.group)?;
    secrets.set(
        &ai_grant_key(&conn.id),
        &conn
            .ai_grant(ssh.as_deref())
            .seal(&secret, &conn.id, &password),
    )
}

/// Removes a grant; if the keychain refuses, overwrites it with something that never verifies.
fn revoke_ai_grant(secrets: &dyn SecretStore, id: &str) -> AppResult<()> {
    let key = ai_grant_key(id);
    secrets.delete(&key).or_else(|_| secrets.set(&key, ""))
}

/// Saving `next` would keep or raise an AI access level that only the file claims. On any
/// environment: the dialog was filled from the file, so the user did not pick it.
fn unconfirmed_raise(
    store: &WorkspaceStore,
    secrets: &dyn SecretStore,
    stored: &Connection,
    next: &Connection,
) -> bool {
    let granted = as_granted(store, secrets, stored.clone()).ai_access;
    stored.ai_access != granted && next.ai_access > granted
}

/// `stored` as the app last granted it: the workspace file can be edited by anything running as
/// the user, so an AI access level the keychain does not confirm counts as off. Saving over it then
/// needs the typed name and is audited like any other raise (ADR-0034).
fn as_granted(store: &WorkspaceStore, secrets: &dyn SecretStore, stored: Connection) -> Connection {
    if stored.ai_access == AiAccess::Off {
        return stored;
    }
    let confirmed = (|| {
        let secret = secrets.get(AI_GRANT_SECRET).ok()??;
        let sealed = secrets.get(&ai_grant_key(&stored.id)).ok()??;
        let password = secrets.get(&stored.id).ok()??;
        let ssh = store.inherited_ssh(&stored.group).ok()?;
        stored
            .ai_grant(ssh.as_deref())
            .is_sealed_by(&sealed, &secret, &stored.id, &password)
            .then_some(())
    })()
    .is_some();
    if confirmed {
        stored
    } else {
        Connection {
            ai_access: AiAccess::Off,
            ..stored
        }
    }
}

/// A connection relabelled staging or production must not leave clear text in the history.
fn remask_history(history: &History, conn: &Connection) {
    if let Err(e) = history.remask(conn) {
        eprintln!("quarry: could not mask the query history of a protected connection: {e}");
    }
}

/// Deletes a connection: removes it from the workspace, then closes its session (recording the end of
/// an unlock right away) and removes its keychain password. Protected connections need `confirmation` =
/// their name.
#[tauri::command]
pub async fn delete_connection(
    store: State<'_, WorkspaceStore>,
    secrets: State<'_, Secrets>,
    sessions: State<'_, Sessions>,
    audit: State<'_, Arc<AuditLog>>,
    connection_id: String,
    confirmation: Option<String>,
) -> AppResult<Workspace> {
    remove_connection(
        &store,
        &**secrets,
        &sessions,
        &connection_id,
        confirmation.as_deref(),
        |closed| record_end_of_unlock(&audit, closed),
    )
    .await
}

async fn remove_connection(
    store: &WorkspaceStore,
    secrets: &dyn SecretStore,
    sessions: &Sessions,
    id: &str,
    confirmation: Option<&str>,
    on_closed: impl FnOnce(Option<Arc<Session>>),
) -> AppResult<Workspace> {
    // The store checks the typed name; a refusal touches nothing else.
    let (ws, _) = store.delete_connection(id, confirmation)?;
    // Deleted first, then closed: a connect racing this one can no longer find the connection, and the
    // generation bump stops one already in flight.
    on_closed(sessions.close(id).await);
    // No orphaned password. The connection is already gone, so a keychain failure (e.g. a denied prompt)
    // does not undo the deletion; the entry stays under a random id nothing will reuse.
    for gone in [
        secrets.delete(id),
        revoke_ai_grant(secrets, id),
        secrets.delete(&crate::ask::confirmed_account(id)),
    ] {
        if let Err(e) = gone {
            eprintln!("quarry: could not remove a keychain item of a deleted connection: {e}");
        }
    }
    Ok(ws)
}

#[tauri::command]
pub fn delete_group(store: State<'_, WorkspaceStore>, group_id: String) -> AppResult<Workspace> {
    store.delete_group(&group_id)
}

/// A session that ends while unlocked (edit, disconnect, replacement) gets its `lock` audit entry.
fn record_end_of_unlock(audit: &AuditLog, closed: Option<Arc<Session>>) {
    if let Some(s) = closed
        && s.lock_writes()
        && let Err(e) = audit.record(s.connection(), AuditEvent::Lock)
    {
        eprintln!("quarry: could not record a lock: {e}");
    }
}

/// When the target (host, port, user, database) or the trusted CA changes, the old password must not
/// follow it (ADR-0029): it is replaced by `password`, or removed. If storing the new one fails, the old one is removed anyway.
async fn save_connection(
    store: &WorkspaceStore,
    secrets: &dyn SecretStore,
    sessions: &Sessions,
    connection: Connection,
    confirmation: Option<&str>,
    password: Option<String>,
) -> AppResult<(Workspace, Option<Arc<Session>>)> {
    let id = connection.id.clone();
    let previous = store.connection(&id).ok();
    let target_changed =
        previous.is_some_and(|p| !p.same_target(&connection) || p.ca_cert != connection.ca_cert);
    // Close first: no statement may run on the old session once the new settings are saved.
    let closed = sessions.close(&id).await;
    let saved = connection.clone();
    // The store compares with the file; an AI access level only the file claims is not a level the
    // user gave (ADR-0034), so the name is asked for here as if it were being raised from off.
    if let Ok(stored) = store.connection(&id) {
        let unconfirmed = unconfirmed_raise(store, secrets, &stored, &connection);
        let granted = as_granted(store, secrets, stored);
        if (unconfirmed || granted.needs_confirmation_to_change_to(&connection))
            && confirmation != Some(granted.name.as_str())
        {
            return Err(AppError::ConfirmationRequired(format!(
                "changing '{}' needs a typed confirmation of its name",
                granted.name
            )));
        }
    }
    let ws = match confirmation {
        None => store.upsert_connection(connection)?,
        Some(c) => store.confirm_connection_change(connection, c)?,
    };
    // The old grant goes right after the file, before the password: whatever fails below, no grant
    // is left for settings or a password that are no longer the saved ones (ADR-0034).
    revoke_ai_grant(secrets, &id)?;
    match password {
        Some(p) => {
            if let Err(e) = secrets.set(&id, &p) {
                if target_changed {
                    secrets.delete(&id)?;
                }
                return Err(e);
            }
        }
        None if target_changed => secrets.delete(&id)?,
        None => {}
    }
    // Last: the grant is sealed with the password that is stored now.
    store_ai_grant(store, secrets, &saved)?;
    Ok((ws, closed))
}

type Secrets = Arc<dyn SecretStore>;

/// `invalid_password` (28P01) and `invalid_authorization_specification` (28000).
fn is_auth_failure(e: &AppError) -> bool {
    matches!(e, AppError::Db { sqlstate: Some(code), .. } if code.starts_with("28"))
}

/// Stores (or with `None`, removes) the connection's password in the OS keychain.
#[tauri::command]
pub fn set_password(
    store: State<'_, WorkspaceStore>,
    secrets: State<'_, Secrets>,
    connection_id: String,
    password: Option<String>,
) -> AppResult<()> {
    set_password_for(&store, &**secrets, &connection_id, password)
}

fn set_password_for(
    store: &WorkspaceStore,
    secrets: &dyn SecretStore,
    connection_id: &str,
    password: Option<String>,
) -> AppResult<()> {
    let conn = store.connection(connection_id)?;
    // The grant is sealed with the password: it is renewed only for a level the app itself granted.
    // Without a stored password there is no grant; the connection's dialog gives one on save.
    let granted = as_granted(store, secrets, conn);
    revoke_ai_grant(secrets, connection_id)?;
    match password {
        Some(p) => secrets.set(connection_id, &p)?,
        None => secrets.delete(connection_id)?,
    }
    store_ai_grant(store, secrets, &granted)
}

/// Opens a session. The read-only mode comes from the stored connection, never from the caller.
#[tauri::command]
pub async fn connect(
    store: State<'_, WorkspaceStore>,
    secrets: State<'_, Secrets>,
    sessions: State<'_, Sessions>,
    audit: State<'_, Arc<AuditLog>>,
    connection_id: String,
) -> AppResult<SessionInfo> {
    let generation = sessions.generation(&connection_id).await;
    let conn = store.connection(&connection_id)?;
    let password = secrets.get(&connection_id)?;
    let ssh = store.inherited_ssh(&conn.group)?;
    let session = match Session::connect(&conn, password.as_deref(), ssh.as_deref()).await {
        Ok(s) => s,
        Err(e) => {
            // Rejected credentials: the cached copy may be stale (changed in Keychain Access, rotated).
            if is_auth_failure(&e) {
                secrets.forget(&connection_id);
            }
            return Err(e);
        }
    };
    let info = session.info(&connection_id);
    let (_, replaced) = sessions.insert(connection_id, generation, session).await?;
    record_end_of_unlock(&audit, replaced);
    Ok(info)
}

#[tauri::command]
pub async fn disconnect(
    sessions: State<'_, Sessions>,
    audit: State<'_, Arc<AuditLog>>,
    connection_id: String,
) -> AppResult<()> {
    record_end_of_unlock(&audit, sessions.close(&connection_id).await);
    Ok(())
}

/// `row_limit` defaults to 1000 and is clamped to 100,000. `confirmation` (the database name) is
/// required for a write on an unlocked production session; such writes are audited (ADR-0016).
#[tauri::command]
pub async fn execute_query(
    sessions: State<'_, Sessions>,
    audit: State<'_, Arc<AuditLog>>,
    history: State<'_, History>,
    connection_id: String,
    sql: String,
    row_limit: Option<u32>,
    confirmation: Option<String>,
) -> AppResult<QueryResult> {
    let session = sessions.get(&connection_id).await?;
    // The session's own snapshot: what was really connected to, even if the stored one changed since.
    let conn = session.connection().clone();
    let record = |event: AuditEvent| audit.record(&conn, event);
    let opts = ExecOptions {
        limit: Some(row_limit.map_or(crate::db::ROW_LIMIT, |n| n as usize)),
        confirmation: confirmation.as_deref(),
        audit: Some(&record),
    };
    let result = session.execute_with(&sql, opts).await;
    history.record_quietly(&conn, &sql, &result);
    result
}

/// Query history, newest first (ADR-0018). `search` matches statement text and connection name.
#[tauri::command]
pub fn list_history(
    history: State<'_, History>,
    search: Option<String>,
    connection_id: Option<String>,
    before: Option<i64>,
    limit: Option<u32>,
) -> AppResult<Vec<HistoryEntry>> {
    history.list(search.as_deref(), connection_id.as_deref(), before, limit)
}

#[tauri::command]
pub fn clear_history(history: State<'_, History>) -> AppResult<()> {
    history.clear()
}

#[tauri::command]
pub fn list_saved_queries(history: State<'_, History>) -> AppResult<Vec<SavedQuery>> {
    history.saved_queries()
}

/// Creates (no `id`) or updates a saved query (ADR-0022). Saving never runs anything.
#[tauri::command]
pub fn save_query(history: State<'_, History>, query: SavedQueryInput) -> AppResult<SavedQuery> {
    history.save_query(query)
}

#[tauri::command]
pub fn delete_saved_query(history: State<'_, History>, id: String) -> AppResult<()> {
    history.delete_saved_query(&id)
}

/// Saves an export (ADR-0025). The native save dialog is opened here, so the file path always comes
/// from the user's own choice in the OS dialog, never from the webview. `None` if they cancelled.
/// The file is private (0600): exports usually hold customer data.
#[tauri::command]
pub async fn export_to_file(
    app: tauri::AppHandle,
    file_name: String,
    contents: String,
) -> AppResult<Option<String>> {
    let Some(path) = ask_save_path(&app, &file_name).await? else {
        return Ok(None);
    };
    crate::files::write_private(&path, contents.as_bytes())?;
    Ok(Some(path.display().to_string()))
}

/// Saves the rows the grid holds as an XLSX workbook (ADR-0030), through the same native save
/// dialog and private file as the text formats. `None` if they cancelled.
#[tauri::command]
pub async fn export_xlsx(
    app: tauri::AppHandle,
    file_name: String,
    columns: Vec<crate::xlsx::XlsxColumn>,
    rows: Vec<Vec<serde_json::Value>>,
) -> AppResult<Option<String>> {
    let joined =
        |e: tokio::task::JoinError| AppError::Invalid(format!("the XLSX export stopped: {e}"));
    // Built before the dialog: a value Excel cannot hold fails before anything is asked or written.
    let sheet = tokio::task::spawn_blocking(move || {
        let mut sheet = crate::xlsx::XlsxWriter::new(columns)?;
        for row in &rows {
            sheet.push(row)?;
        }
        Ok::<_, AppError>(sheet)
    })
    .await
    .map_err(joined)??;
    let Some(path) = ask_save_path(&app, &file_name).await? else {
        return Ok(None);
    };
    let shown = path.display().to_string();
    tokio::task::spawn_blocking(move || {
        let mut file = crate::files::PrivateFile::create(&path)?;
        sheet.finish(&mut file)?;
        file.commit()?;
        Ok::<_, AppError>(())
    })
    .await
    .map_err(joined)??;
    Ok(Some(shown))
}

/// Rows `offset..offset + limit` of a SELECT, run again in a read-only transaction (ADR-0027).
#[tauri::command]
pub async fn fetch_page(
    sessions: State<'_, Sessions>,
    connection_id: String,
    sql: String,
    offset: u64,
    limit: u32,
) -> AppResult<QueryResult> {
    sessions
        .get(&connection_id)
        .await?
        .postgres(Capability::Paging)?
        .fetch_page(&sql, offset, limit as usize)
        .await
}

/// Runs a SELECT again (read-only) and streams every row into a file the user picks in the native
/// save dialog (ADR-0027). `None` if they cancelled the dialog.
#[tauri::command]
pub async fn export_query(
    app: tauri::AppHandle,
    sessions: State<'_, Sessions>,
    connection_id: String,
    sql: String,
    format: ExportFormat,
    header: bool,
    file_name: String,
) -> AppResult<Option<ExportSummary>> {
    let session = sessions.get(&connection_id).await?;
    // Refused before the dialog: no file is asked for an export that cannot run.
    let session = session.postgres(Capability::FullExport)?;
    let Some(path) = ask_save_path(&app, &file_name).await? else {
        return Ok(None);
    };
    session
        .export_all(&sql, format, header, &path)
        .await
        .map(Some)
}

/// Picks a CA certificate file with the native open dialog (ADR-0029); `None` if cancelled. The path
/// is only stored with the connection; the file is read when connecting.
#[tauri::command]
pub async fn choose_certificate(app: tauri::AppHandle) -> AppResult<Option<String>> {
    use tauri_plugin_dialog::DialogExt;
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .add_filter("Certificates", &["pem", "crt", "cer"])
        .pick_file(move |p| {
            let _ = tx.send(p);
        });
    let Some(chosen) = rx.await.ok().flatten() else {
        return Ok(None);
    };
    chosen
        .into_path()
        .map(|p| Some(p.display().to_string()))
        .map_err(|e| AppError::Invalid(format!("cannot use that file: {e}")))
}

/// The native save dialog, opened here so the path is the user's own choice (ADR-0025).
async fn ask_save_path(
    app: &tauri::AppHandle,
    file_name: &str,
) -> AppResult<Option<std::path::PathBuf>> {
    use tauri_plugin_dialog::DialogExt;
    let name = std::path::Path::new(file_name)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("export.txt")
        .to_string();
    let ext = std::path::Path::new(&name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("txt")
        .to_string();
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_file_name(&name)
        .add_filter(ext.to_uppercase(), &[ext.as_str()])
        .save_file(move |p| {
            let _ = tx.send(p);
        });
    let Some(chosen) = rx.await.ok().flatten() else {
        return Ok(None);
    };
    chosen
        .into_path()
        .map(Some)
        .map_err(|e| AppError::Invalid(format!("cannot save there: {e}")))
}

/// The newest audit events, newest first (read-only view of the log, ADR-0016).
#[tauri::command]
pub fn read_audit_log(
    audit: State<'_, Arc<AuditLog>>,
    limit: Option<u32>,
) -> AppResult<Vec<serde_json::Value>> {
    audit.recent(limit.unwrap_or(500).clamp(1, 5_000) as usize)
}

/// Planner estimate of the rows a write would touch, for its confirmation (ADR-0024). Plans the
/// statement in a rolled-back read-only transaction; never executes it.
#[tauri::command]
pub async fn estimate_rows(
    sessions: State<'_, Sessions>,
    connection_id: String,
    sql: String,
) -> AppResult<Estimate> {
    sessions
        .get(&connection_id)
        .await?
        .postgres(Capability::Estimate)?
        .estimate_rows(&sql)
        .await
}

/// Whether and how a table can be edited in the grid (ADR-0026). Read-only catalog queries.
#[tauri::command]
pub async fn edit_target(
    sessions: State<'_, Sessions>,
    connection_id: String,
    table: u32,
) -> AppResult<EditTarget> {
    sessions
        .get(&connection_id)
        .await?
        .postgres(Capability::GridEdit)?
        .edit_target(table)
        .await
}

/// The statements a grid edit would run, with literals; runs nothing.
#[tauri::command]
pub async fn preview_edits(
    sessions: State<'_, Sessions>,
    connection_id: String,
    batch: EditBatch,
) -> AppResult<Vec<String>> {
    sessions
        .get(&connection_id)
        .await?
        .postgres(Capability::GridEdit)?
        .preview_edits(&batch)
        .await
}

/// Applies grid edits in one transaction (ADR-0026). Production: only while unlocked, with the
/// database name, audited like any production write. Each statement goes to the history.
#[tauri::command]
pub async fn apply_edits(
    sessions: State<'_, Sessions>,
    audit: State<'_, Arc<AuditLog>>,
    history: State<'_, History>,
    connection_id: String,
    batch: EditBatch,
    confirmation: Option<String>,
) -> AppResult<ApplyResult> {
    let session = sessions.get(&connection_id).await?;
    let conn = session.connection().clone();
    let record = |event: AuditEvent| audit.record(&conn, event);
    let result = session
        .postgres(Capability::GridEdit)?
        .apply_edits(&batch, confirmation.as_deref(), &record)
        .await;
    if let Ok(r) = &result {
        for sql in &r.statements {
            history.record_applied(&conn, sql);
        }
    }
    result
}

/// Temporarily allows writes on a production session (ADR-0016). `confirmation` must be the database
/// name and `reason` is required; both, and the duration, go to the audit log first (fail closed).
#[tauri::command]
pub async fn unlock_writes(
    sessions: State<'_, Sessions>,
    audit: State<'_, Arc<AuditLog>>,
    connection_id: String,
    minutes: u32,
    reason: String,
    confirmation: String,
) -> AppResult<SessionInfo> {
    let session = sessions.get(&connection_id).await?;
    let conn = session.connection().clone();
    let reason = reason.trim().to_string();
    if reason.is_empty() {
        return Err(AppError::Invalid(
            "a reason is required to unlock writes".into(),
        ));
    }
    session.check_unlock(minutes, &confirmation)?;
    audit.record(&conn, AuditEvent::Unlock { minutes, reason })?;
    let duration = Duration::from_secs(u64::from(minutes) * 60);
    let id = session.start_unlock(duration);
    let (audit, expiring) = (audit.inner().clone(), session.clone());
    tauri::async_runtime::spawn(async move {
        // Short naps instead of one long sleep: the session checks the wall clock too, so after the
        // machine wakes up the expiry is noticed (and audited) within seconds.
        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            if !expiring.is_current_unlock(id) {
                break; // locked, replaced, or the session ended
            }
            if expiring.unlocked_until().is_none() {
                if expiring.expire(id)
                    && let Err(e) = audit.record(&conn, AuditEvent::Expired)
                {
                    eprintln!("quarry: could not record an expired unlock: {e}");
                }
                break;
            }
        }
    });
    Ok(session.info(&connection_id))
}

/// Ends a write unlock early.
#[tauri::command]
pub async fn lock_writes(
    sessions: State<'_, Sessions>,
    audit: State<'_, Arc<AuditLog>>,
    connection_id: String,
) -> AppResult<SessionInfo> {
    let session = sessions.get(&connection_id).await?;
    // Lock first: taking writes away never waits for the log.
    if session.lock_writes()
        && let Err(e) = audit.record(session.connection(), AuditEvent::Lock)
    {
        eprintln!("quarry: could not record a lock: {e}");
    }
    Ok(session.info(&connection_id))
}

/// Schemas, relations and functions for the explorer (read-only catalog queries).
#[tauri::command]
pub async fn list_schema(
    sessions: State<'_, Sessions>,
    connection_id: String,
) -> AppResult<SchemaTree> {
    sessions.get(&connection_id).await?.schema_tree().await
}

/// Columns of one relation, loaded when the user expands it.
#[tauri::command]
pub async fn list_columns(
    sessions: State<'_, Sessions>,
    connection_id: String,
    relation: u32,
) -> AppResult<Vec<ColumnInfo>> {
    sessions.get(&connection_id).await?.columns(relation).await
}

/// Columns, constraints, indexes, references, triggers and a generated DDL script of one relation.
#[tauri::command]
pub async fn describe_relation(
    sessions: State<'_, Sessions>,
    connection_id: String,
    relation: u32,
) -> AppResult<RelationDetails> {
    sessions
        .get(&connection_id)
        .await?
        .postgres(Capability::Structure)?
        .relation_details(relation)
        .await
}

/// Tables, columns and foreign keys of one schema for the ER diagram.
#[tauri::command]
pub async fn schema_graph(
    sessions: State<'_, Sessions>,
    connection_id: String,
    schema: String,
) -> AppResult<SchemaGraph> {
    sessions
        .get(&connection_id)
        .await?
        .postgres(Capability::Diagram)?
        .schema_graph(&schema)
        .await
}

/// Wraparound, table maintenance, running vacuums and xmin holders of the connected database.
#[tauri::command]
pub async fn database_health(
    sessions: State<'_, Sessions>,
    connection_id: String,
) -> AppResult<Health> {
    sessions
        .get(&connection_id)
        .await?
        .postgres(Capability::Health)?
        .health()
        .await
}

#[tauri::command]
pub async fn cancel_query(sessions: State<'_, Sessions>, connection_id: String) -> AppResult<()> {
    sessions.get(&connection_id).await?.cancel().await
}

/// For editor warnings (risk flags, statement kinds). Enforcement happens again in `execute_query`.
#[tauri::command]
pub fn classify_sql(sql: String, engine: Option<Engine>) -> AppResult<Vec<Statement>> {
    driver::classify(engine.unwrap_or_default(), &sql)
        .map_err(|ClassifyError::Parse(m)| AppError::Parse(m))
}

/// The supported engines and what each can do (ADR-0032); the frontend hides the rest.
#[tauri::command]
pub fn list_engines() -> Vec<EngineInfo> {
    driver::engines()
}

/// Connects with unsaved settings and closes again. `password: None` reuses the stored password, but
/// only when host, port, user, database and the trusted CA are unchanged, so it is never sent to a new
/// target or to a server verified by a different CA (ADR-0029).
#[tauri::command]
pub async fn test_connection(
    store: State<'_, WorkspaceStore>,
    secrets: State<'_, Secrets>,
    connection: Connection,
    password: Option<String>,
) -> AppResult<SessionInfo> {
    let password = match password {
        Some(p) => Some(p),
        None => match store.connection(&connection.id) {
            Ok(stored)
                if stored.same_target(&connection) && stored.ca_cert == connection.ca_cert =>
            {
                secrets.get(&connection.id)?
            }
            _ => None,
        },
    };
    let ssh = store.inherited_ssh(&connection.group)?;
    let session = Session::connect(&connection, password.as_deref(), ssh.as_deref()).await?;
    Ok(session.info(&connection.id))
}

/// The Ask panel's provider settings (ADR-0035). The API key is never part of the answer.
#[tauri::command]
pub fn get_ask_settings(ask: State<'_, Ask>) -> AppResult<AskSettings> {
    ask.settings()
}

/// Saves the provider settings and, in the same call, the API key entered for them. A changed
/// provider or endpoint is audited first, and the stored key does not follow it.
#[tauri::command]
pub fn set_ask_settings(
    ask: State<'_, Ask>,
    settings: ProviderSettings,
    api_key: Option<String>,
) -> AppResult<AskSettings> {
    ask.save_settings(settings, api_key)
}

#[tauri::command]
pub fn delete_ask_api_key(ask: State<'_, Ask>) -> AppResult<AskSettings> {
    ask.delete_key()
}

/// Asks the model about one connection; text and tool calls stream to `on_event`. Nothing in the
/// answer is run: SQL reaches the database only when the user runs it from the editor.
#[tauri::command]
pub async fn ask(
    ask: State<'_, Ask>,
    request: AskRequest,
    on_event: tauri::ipc::Channel<AskEvent>,
) -> AppResult<()> {
    ask.ask(&request, Anthropic::new, &|event| {
        // The panel may be gone; the answer then has no reader.
        let _ = on_event.send(event);
    })
    .await
}

/// What a model is doing with a connection, for the Explorer (display only).
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiActivity {
    connection_id: String,
    /// The Ask panel is writing an answer about it right now.
    asking: bool,
    /// When the MCP server for Claude Code last ran a query on it. That server is another program:
    /// the app only sees what it left in History, so its schema lookups do not show.
    last_mcp: Option<String>,
}

#[tauri::command]
pub fn get_ai_activity(
    ask: State<'_, Ask>,
    history: State<'_, History>,
) -> AppResult<Vec<AiActivity>> {
    let mut all: Vec<AiActivity> = history
        .last_by_source("mcp")?
        .into_iter()
        .map(|(connection_id, at)| AiActivity {
            connection_id,
            asking: false,
            last_mcp: Some(at),
        })
        .collect();
    for id in ask.asking() {
        match all.iter_mut().find(|a| a.connection_id == id) {
            Some(a) => a.asking = true,
            None => all.push(AiActivity {
                connection_id: id,
                asking: true,
                last_mcp: None,
            }),
        }
    }
    Ok(all)
}

#[tauri::command]
pub fn cancel_ask(ask: State<'_, Ask>, id: String) {
    ask.cancel(&id);
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Mutex;

    use super::*;
    use crate::domain::Environment;

    /// Keychain stand-in; `fail_set` simulates a locked keychain.
    #[derive(Default)]
    struct MemorySecrets {
        map: Mutex<HashMap<String, String>>,
        fail_set: bool,
        fail_delete: bool,
    }

    impl SecretStore for MemorySecrets {
        fn get(&self, id: &str) -> AppResult<Option<String>> {
            Ok(self.map.lock().unwrap().get(id).cloned())
        }
        fn set(&self, id: &str, secret: &str) -> AppResult<()> {
            if self.fail_set {
                return Err(AppError::Keychain("locked".into()));
            }
            self.map.lock().unwrap().insert(id.into(), secret.into());
            Ok(())
        }
        fn delete(&self, id: &str) -> AppResult<()> {
            if self.fail_delete {
                return Err(AppError::Keychain("denied".into()));
            }
            self.map.lock().unwrap().remove(id);
            Ok(())
        }
    }

    fn setup() -> (WorkspaceStore, std::path::PathBuf, Connection) {
        let dir = std::env::temp_dir().join(format!(
            "quarry-cmd-{}-{}",
            std::process::id(),
            rand_suffix()
        ));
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
        let prod = Connection {
            id: "p".into(),
            name: "payments".into(),
            group: "g".into(),
            engine: Default::default(),
            env: Environment::Prod,
            host: "a.example".into(),
            port: 5432,
            database: "app".into(),
            user: "u".into(),
            read_only: false,
            ca_cert: None,
            ai_access: Default::default(),
            proxy: None,
        };
        (store, dir, prod)
    }

    fn rand_suffix() -> u64 {
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    }

    #[tokio::test]
    async fn deleting_removes_the_password_and_needs_the_name_for_prod() {
        let (store, dir, prod) = setup();
        let secrets = MemorySecrets::default();
        let sessions = Sessions::default();
        save_connection(
            &store,
            &secrets,
            &sessions,
            prod.clone(),
            None,
            Some("pw".into()),
        )
        .await
        .unwrap();
        let err = remove_connection(&store, &secrets, &sessions, "p", None, |_| {}).await;
        assert!(matches!(err, Err(AppError::ConfirmationRequired(_))));
        assert!(
            remove_connection(&store, &secrets, &sessions, "p", Some("wrong"), |_| {})
                .await
                .is_err()
        );
        assert_eq!(
            secrets.get("p").unwrap().as_deref(),
            Some("pw"),
            "a refused delete touches nothing"
        );
        remove_connection(&store, &secrets, &sessions, "p", Some("payments"), |_| {})
            .await
            .unwrap();
        assert!(store.connection("p").is_err());
        assert_eq!(secrets.get("p").unwrap(), None);
        // Unprotected connections delete without a confirmation.
        let dev = Connection {
            id: "d".into(),
            name: "dev".into(),
            env: Environment::Dev,
            ..prod
        };
        save_connection(&store, &secrets, &sessions, dev, None, None)
            .await
            .unwrap();
        remove_connection(&store, &secrets, &sessions, "d", None, |_| {})
            .await
            .unwrap();
        std::fs::remove_dir_all(dir).ok();
    }

    #[tokio::test]
    async fn a_keychain_failure_does_not_undo_a_delete() {
        let (store, dir, prod) = setup();
        let ok = MemorySecrets::default();
        let sessions = Sessions::default();
        save_connection(&store, &ok, &sessions, prod, None, Some("pw".into()))
            .await
            .unwrap();
        let denied = MemorySecrets {
            map: Mutex::new(HashMap::new()),
            fail_set: true,
            fail_delete: true,
        };
        let mut closed_called = false;
        remove_connection(&store, &denied, &sessions, "p", Some("payments"), |_| {
            closed_called = true
        })
        .await
        .unwrap();
        assert!(closed_called, "the end of a session is always reported");
        assert!(store.connection("p").is_err());
        std::fs::remove_dir_all(dir).ok();
    }

    #[tokio::test]
    async fn saving_stores_the_password_in_the_same_call() {
        let (store, dir, prod) = setup();
        let secrets = MemorySecrets::default();
        let sessions = Sessions::default();
        save_connection(
            &store,
            &secrets,
            &sessions,
            prod.clone(),
            None,
            Some("pw-a".into()),
        )
        .await
        .unwrap();
        assert_eq!(secrets.get("p").unwrap().as_deref(), Some("pw-a"));
        std::fs::remove_dir_all(dir).ok();
    }

    #[tokio::test]
    async fn a_new_target_never_inherits_the_old_password() {
        let (store, dir, prod) = setup();
        let secrets = MemorySecrets::default();
        let sessions = Sessions::default();
        save_connection(
            &store,
            &secrets,
            &sessions,
            prod.clone(),
            None,
            Some("pw-a".into()),
        )
        .await
        .unwrap();
        let moved = Connection {
            host: "b.example".into(),
            ..prod.clone()
        };
        // Confirmed move without a new password: the old one is removed.
        save_connection(
            &store,
            &secrets,
            &sessions,
            moved.clone(),
            Some("payments"),
            None,
        )
        .await
        .unwrap();
        assert_eq!(secrets.get("p").unwrap(), None);
        // Renaming alone keeps it.
        save_connection(
            &store,
            &secrets,
            &sessions,
            moved.clone(),
            None,
            Some("pw-b".into()),
        )
        .await
        .unwrap();
        let renamed = Connection {
            name: "payments-b".into(),
            ..moved
        };
        save_connection(&store, &secrets, &sessions, renamed, Some("payments"), None)
            .await
            .unwrap();
        assert_eq!(secrets.get("p").unwrap().as_deref(), Some("pw-b"));
        std::fs::remove_dir_all(dir).ok();
    }

    #[tokio::test]
    async fn a_new_trusted_ca_never_inherits_the_old_password() {
        let (store, dir, prod) = setup();
        let secrets = MemorySecrets::default();
        let sessions = Sessions::default();
        save_connection(
            &store,
            &secrets,
            &sessions,
            prod.clone(),
            None,
            Some("pw".into()),
        )
        .await
        .unwrap();
        let pinned = Connection {
            ca_cert: Some("/tmp/other-ca.pem".into()),
            ..prod
        };
        save_connection(&store, &secrets, &sessions, pinned, Some("payments"), None)
            .await
            .unwrap();
        assert_eq!(secrets.get("p").unwrap(), None);
        std::fs::remove_dir_all(dir).ok();
    }

    #[tokio::test]
    async fn failed_keychain_write_after_a_move_still_drops_the_old_password() {
        let (store, dir, prod) = setup();
        let ok = MemorySecrets::default();
        let sessions = Sessions::default();
        save_connection(
            &store,
            &ok,
            &sessions,
            prod.clone(),
            None,
            Some("pw-a".into()),
        )
        .await
        .unwrap();
        let locked = MemorySecrets {
            map: Mutex::new(ok.map.lock().unwrap().clone()),
            fail_set: true,
            fail_delete: false,
        };
        let moved = Connection {
            host: "b.example".into(),
            ..prod
        };
        let err = save_connection(
            &store,
            &locked,
            &sessions,
            moved,
            Some("payments"),
            Some("pw-b".into()),
        )
        .await;
        assert!(matches!(err, Err(AppError::Keychain(_))));
        assert_eq!(
            locked.get("p").unwrap(),
            None,
            "the old host's password must not stay attached"
        );
        std::fs::remove_dir_all(dir).ok();
    }

    #[tokio::test]
    async fn rejected_protected_change_touches_no_secret() {
        let (store, dir, prod) = setup();
        let secrets = MemorySecrets::default();
        let sessions = Sessions::default();
        save_connection(
            &store,
            &secrets,
            &sessions,
            prod.clone(),
            None,
            Some("pw-a".into()),
        )
        .await
        .unwrap();
        let moved = Connection {
            host: "b.example".into(),
            ..prod
        };
        let err = save_connection(
            &store,
            &secrets,
            &sessions,
            moved,
            None,
            Some("pw-b".into()),
        )
        .await;
        assert!(matches!(err, Err(AppError::ConfirmationRequired(_))));
        assert_eq!(secrets.get("p").unwrap().as_deref(), Some("pw-a"));
        std::fs::remove_dir_all(dir).ok();
    }

    #[tokio::test]
    async fn ai_access_only_the_file_claims_is_saved_like_a_raise() {
        let (store, dir, prod) = setup();
        let secrets = MemorySecrets::default();
        let sessions = Sessions::default();
        save_connection(
            &store,
            &secrets,
            &sessions,
            prod.clone(),
            None,
            Some("pw".into()),
        )
        .await
        .unwrap();
        // Edited behind the app's back: the file says read, the keychain has no grant.
        let claimed = Connection {
            ai_access: AiAccess::Read,
            ..prod.clone()
        };
        let mut ws = store.load().unwrap();
        ws.connections[0] = claimed.clone();
        store.save(&ws).unwrap();
        assert_eq!(
            as_granted(&store, &secrets, claimed.clone()).ai_access,
            AiAccess::Off
        );
        // Saving it unchanged in the app is a raise from off: it needs the name, and gives no grant.
        let err = save_connection(&store, &secrets, &sessions, claimed.clone(), None, None).await;
        assert!(matches!(err, Err(AppError::ConfirmationRequired(_))));
        assert_eq!(secrets.get(&ai_grant_key("p")).unwrap(), None);
        // A forged item does not make the claim a grant either, nor does entering the password.
        secrets
            .set(
                &ai_grant_key("p"),
                &serde_json::to_string(&claimed.ai_grant(None)).unwrap(),
            )
            .unwrap();
        let err = save_connection(&store, &secrets, &sessions, claimed.clone(), None, None).await;
        assert!(matches!(err, Err(AppError::ConfirmationRequired(_))));
        set_password_for(&store, &secrets, "p", Some("pw".into())).unwrap();
        assert_eq!(secrets.get(&ai_grant_key("p")).unwrap(), None);
        // The same on a connection nothing protects: raising from what was granted needs the name.
        let dev = Connection {
            id: "d".into(),
            name: "dev".into(),
            env: Environment::Dev,
            read_only: false,
            ..prod.clone()
        };
        save_connection(
            &store,
            &secrets,
            &sessions,
            dev.clone(),
            None,
            Some("pw".into()),
        )
        .await
        .unwrap();
        let dev_claimed = Connection {
            ai_access: AiAccess::Read,
            ..dev
        };
        let mut ws = store.load().unwrap();
        ws.connections[1] = dev_claimed.clone();
        store.save(&ws).unwrap();
        let err = save_connection(&store, &secrets, &sessions, dev_claimed, None, None).await;
        assert!(matches!(err, Err(AppError::ConfirmationRequired(_))));
        // With the name it is granted, and from then on the level is the app's own.
        save_connection(
            &store,
            &secrets,
            &sessions,
            claimed.clone(),
            Some("payments"),
            None,
        )
        .await
        .unwrap();
        assert_eq!(
            as_granted(&store, &secrets, claimed.clone()).ai_access,
            AiAccess::Read
        );
        save_connection(&store, &secrets, &sessions, claimed, None, None)
            .await
            .unwrap();
        std::fs::remove_dir_all(dir).ok();
    }

    #[tokio::test]
    async fn saving_writes_the_ai_grant_and_off_or_deleting_removes_it() {
        let (store, dir, prod) = setup();
        let secrets = MemorySecrets::default();
        let sessions = Sessions::default();
        let granted = Connection {
            ai_access: AiAccess::Read,
            ..prod
        };
        save_connection(
            &store,
            &secrets,
            &sessions,
            granted.clone(),
            Some("payments"),
            None,
        )
        .await
        .unwrap();
        let key = ai_grant_key("p");
        assert_eq!(
            secrets.get(&key).unwrap(),
            None,
            "no password, nothing to seal the grant with"
        );
        save_connection(
            &store,
            &secrets,
            &sessions,
            granted.clone(),
            Some("payments"),
            Some("pw".into()),
        )
        .await
        .unwrap();
        let secret = secrets.get(AI_GRANT_SECRET).unwrap().unwrap();
        let sealed = secrets.get(&key).unwrap().unwrap();
        let grant = granted.ai_grant(None);
        assert!(grant.is_sealed_by(&sealed, &secret, "p", "pw"));
        // A new password renews the seal; the old one no longer fits.
        set_password_for(&store, &secrets, "p", Some("pw2".into())).unwrap();
        let resealed = secrets.get(&key).unwrap().unwrap();
        assert!(grant.is_sealed_by(&resealed, &secret, "p", "pw2"));
        assert!(!grant.is_sealed_by(&sealed, &secret, "p", "pw2"));
        let off = Connection {
            ai_access: AiAccess::Off,
            ..granted.clone()
        };
        store_ai_grant(&store, &secrets, &off).unwrap();
        assert_eq!(secrets.get(&key).unwrap(), None);
        store_ai_grant(&store, &secrets, &granted).unwrap();
        remove_connection(&store, &secrets, &sessions, "p", Some("payments"), |_| {})
            .await
            .unwrap();
        assert_eq!(
            secrets.get(&key).unwrap(),
            None,
            "no grant left for a deleted connection"
        );
        std::fs::remove_dir_all(dir).ok();
    }
}
