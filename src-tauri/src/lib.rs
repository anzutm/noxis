pub mod clipboard;
pub mod commands;
pub mod config;
pub mod crypto;
pub mod error;
pub mod generator;
pub mod state;
pub mod tray;
pub mod vault;

use tauri::{Manager, WindowEvent};

use crate::clipboard::ClipboardState;
use crate::config::ConfigStore;
use crate::state::AppState;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let config_store = ConfigStore::load_default();
    let cfg = config_store.snapshot();

    let app_state = AppState::with_default_path_and_config(cfg.auto_lock_secs, cfg.close_to_tray)
        .expect("failed to resolve default vault path");
    let clipboard_state = ClipboardState::with_clear_secs(cfg.clipboard_clear_secs);

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .manage(config_store)
        .manage(app_state)
        .manage(clipboard_state)
        .setup(|app| {
            tray::setup_tray(app)?;
            state::spawn_auto_lock_watcher(app.handle().clone());
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() != "main" {
                return;
            }
            if let WindowEvent::CloseRequested { api, .. } = event {
                let app = window.app_handle();
                if app.state::<AppState>().close_to_tray() {
                    api.prevent_close();
                    let _ = window.hide();
                } else {
                    app.state::<AppState>().lock();
                    let _ = app
                        .state::<ClipboardState>()
                        .smart_clear_sync(None, "vault_locked", None);
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::vault_status,
            commands::init_vault,
            commands::unlock_vault,
            commands::lock_vault,
            commands::touch_activity,
            commands::set_auto_lock_timeout,
            commands::set_close_to_tray,
            commands::list_entries,
            commands::get_entry_secret,
            commands::upsert_entry,
            commands::delete_entry,
            commands::change_master_password,
            commands::generate_password,
            commands::copy_to_clipboard,
            commands::clear_clipboard,
            commands::set_clipboard_clear_timeout,
            commands::create_group,
            commands::rename_group,
            commands::delete_group,
            commands::reorder_entries,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
