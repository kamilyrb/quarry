#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "wired into the query executor in the next milestone"
    )
)]
mod classifier;
mod commands;
mod domain;
mod error;
mod workspace;

use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let dir = app.path().app_config_dir()?;
            app.manage(workspace::WorkspaceStore::new(&dir));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_workspace,
            commands::upsert_group,
            commands::upsert_connection,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
