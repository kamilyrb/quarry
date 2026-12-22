mod ask;
mod audit;
mod classifier;
mod commands;
mod db;
mod domain;
mod driver;
mod error;
mod files;
mod history;
pub mod mcp;
mod proxy;
mod redact;
mod secrets;
mod tunnel;
mod workspace;
mod xlsx;

use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let dir = app.path().app_config_dir()?;
            app.manage(workspace::WorkspaceStore::new(&dir));
            app.manage(<driver::Sessions>::default());
            let data = app.path().app_data_dir()?;
            let audit = std::sync::Arc::new(audit::AuditLog::new(&data));
            app.manage(audit.clone());
            app.manage(history::History::new(&data));
            let secrets: std::sync::Arc<dyn secrets::SecretStore> =
                std::sync::Arc::new(secrets::CachedSecrets::new(secrets::Keychain));
            app.manage(secrets.clone());
            app.manage(ask::Ask::new(&dir, &data, secrets, audit));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_workspace,
            commands::upsert_group,
            commands::upsert_connection,
            commands::confirm_connection_change,
            commands::delete_connection,
            commands::delete_group,
            commands::set_password,
            commands::test_connection,
            commands::connect,
            commands::disconnect,
            commands::execute_query,
            commands::cancel_query,
            commands::estimate_rows,
            commands::edit_target,
            commands::preview_edits,
            commands::apply_edits,
            commands::unlock_writes,
            commands::lock_writes,
            commands::list_schema,
            commands::list_columns,
            commands::describe_relation,
            commands::schema_graph,
            commands::database_health,
            commands::classify_sql,
            commands::list_engines,
            commands::list_history,
            commands::clear_history,
            commands::read_audit_log,
            commands::list_saved_queries,
            commands::save_query,
            commands::delete_saved_query,
            commands::export_to_file,
            commands::export_xlsx,
            commands::fetch_page,
            commands::export_query,
            commands::choose_certificate,
            commands::get_ask_settings,
            commands::get_ai_activity,
            commands::set_ask_settings,
            commands::delete_ask_api_key,
            commands::ask,
            commands::cancel_ask,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
