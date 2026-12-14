pub mod commands;
pub mod crypto;
pub mod error;
pub mod generator;
pub mod state;
pub mod vault;

use crate::state::AppState;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app_state = AppState::with_default_path().expect("failed to resolve default vault path");

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .manage(app_state)
        .setup(|app| {
            state::spawn_auto_lock_watcher(app.handle().clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::vault_status,
            commands::init_vault,
            commands::unlock_vault,
            commands::lock_vault,
            commands::touch_activity,
            commands::set_auto_lock_timeout,
            commands::list_entries,
            commands::get_entry_secret,
            commands::upsert_entry,
            commands::delete_entry,
            commands::change_master_password,
            commands::generate_password,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
