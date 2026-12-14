use tauri::{AppHandle, Emitter, State};
use zeroize::Zeroizing;

use crate::clipboard::{ClipboardState, CopyClipboardResult};
use crate::config::ConfigStore;
use crate::error::VaultError;
use crate::generator::{self, PasswordGenOptions};
use crate::state::{
    AppState, EntryDetail, EntrySummary, UpsertEntryInput, VAULT_LOCKED_EVENT, VaultLockedPayload,
    VaultStatus,
};
use crate::tray;

#[tauri::command]
pub fn vault_status(
    state: State<'_, AppState>,
    clipboard: State<'_, ClipboardState>,
) -> VaultStatus {
    let mut status = state.status();
    status.clipboard_clear_secs = clipboard.clear_after_secs();
    status
}

#[tauri::command]
pub async fn init_vault(
    master_password: String,
    app: AppHandle,
    state: State<'_, AppState>,
    clipboard: State<'_, ClipboardState>,
) -> Result<VaultStatus, VaultError> {
    let master_password = Zeroizing::new(master_password);
    let mut status = state.init_vault(master_password).await?;
    status.clipboard_clear_secs = clipboard.clear_after_secs();
    tray::sync_tray_state(&app, true);
    Ok(status)
}

#[tauri::command]
pub async fn unlock_vault(
    master_password: String,
    app: AppHandle,
    state: State<'_, AppState>,
    clipboard: State<'_, ClipboardState>,
) -> Result<VaultStatus, VaultError> {
    let master_password = Zeroizing::new(master_password);
    let mut status = state.unlock_vault(master_password).await?;
    status.clipboard_clear_secs = clipboard.clear_after_secs();
    tray::sync_tray_state(&app, true);
    Ok(status)
}

#[tauri::command]
pub fn lock_vault(
    app: AppHandle,
    state: State<'_, AppState>,
    clipboard: State<'_, ClipboardState>,
) {
    let was_unlocked = state.lock();
    tray::sync_tray_state(&app, false);
    if was_unlocked {
        let _ = app.emit(VAULT_LOCKED_EVENT, VaultLockedPayload { reason: "manual" });
    }
    clipboard.smart_clear_async("vault_locked", app);
}

#[tauri::command]
pub fn touch_activity(state: State<'_, AppState>) {
    state.touch_activity();
}

#[tauri::command]
pub fn set_auto_lock_timeout(
    seconds: u64,
    state: State<'_, AppState>,
    config: State<'_, ConfigStore>,
) -> Result<(), VaultError> {
    config.update_and_save(|cfg| cfg.auto_lock_secs = seconds)?;
    state.set_auto_lock_timeout(seconds);
    Ok(())
}

#[tauri::command]
pub fn set_close_to_tray(
    enabled: bool,
    state: State<'_, AppState>,
    config: State<'_, ConfigStore>,
) -> Result<(), VaultError> {
    config.update_and_save(|cfg| cfg.close_to_tray = enabled)?;
    state.set_close_to_tray(enabled);
    Ok(())
}

#[tauri::command]
pub fn list_entries(state: State<'_, AppState>) -> Result<Vec<EntrySummary>, VaultError> {
    state.list_entries()
}

#[tauri::command]
pub fn get_entry_secret(
    id: String,
    state: State<'_, AppState>,
) -> Result<EntryDetail, VaultError> {
    state.get_entry_secret(&id)
}

#[tauri::command]
pub async fn upsert_entry(
    input: UpsertEntryInput,
    state: State<'_, AppState>,
) -> Result<EntrySummary, VaultError> {
    state.upsert_entry(input).await
}

#[tauri::command]
pub async fn delete_entry(id: String, state: State<'_, AppState>) -> Result<(), VaultError> {
    state.delete_entry(id).await
}

#[tauri::command]
pub async fn change_master_password(
    current_password: String,
    new_password: String,
    state: State<'_, AppState>,
) -> Result<(), VaultError> {
    let current_password = Zeroizing::new(current_password);
    let new_password = Zeroizing::new(new_password);
    state
        .change_master_password(current_password, new_password)
        .await
}

#[tauri::command]
pub fn generate_password(options: Option<PasswordGenOptions>) -> Result<String, VaultError> {
    let opts = options.unwrap_or_default();
    let mut generated = generator::generate_password(&opts)?;
    Ok(std::mem::take(&mut *generated))
}

#[tauri::command]
pub async fn copy_to_clipboard(
    text: String,
    sensitive: bool,
    app: AppHandle,
    clipboard: State<'_, ClipboardState>,
) -> Result<CopyClipboardResult, VaultError> {
    let text = Zeroizing::new(text);
    let clipboard_state = clipboard.inner().clone();
    tauri::async_runtime::spawn_blocking(move || clipboard_state.copy_sync(text, sensitive, Some(app)))
        .await
        .map_err(|_| VaultError::ClipboardError("clipboard task failed".to_string()))?
}

#[tauri::command]
pub async fn clear_clipboard(
    app: AppHandle,
    clipboard: State<'_, ClipboardState>,
) -> Result<bool, VaultError> {
    let clipboard_state = clipboard.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        clipboard_state.smart_clear_sync(None, "manual", Some(&app))
    })
    .await
    .map_err(|_| VaultError::ClipboardError("clipboard clear task failed".to_string()))?
}

#[tauri::command]
pub fn set_clipboard_clear_timeout(
    seconds: u64,
    clipboard: State<'_, ClipboardState>,
    config: State<'_, ConfigStore>,
) -> Result<(), VaultError> {
    config.update_and_save(|cfg| cfg.clipboard_clear_secs = seconds)?;
    clipboard.set_clear_after_secs(seconds);
    Ok(())
}

#[tauri::command]
pub async fn create_group(
    name: String,
    state: State<'_, AppState>,
) -> Result<Vec<String>, VaultError> {
    state.create_group(name).await
}

#[tauri::command]
pub async fn rename_group(
    old_name: String,
    new_name: String,
    state: State<'_, AppState>,
) -> Result<Vec<String>, VaultError> {
    state.rename_group(old_name, new_name).await
}

#[tauri::command]
pub async fn delete_group(
    name: String,
    state: State<'_, AppState>,
) -> Result<Vec<String>, VaultError> {
    state.delete_group(name).await
}

#[tauri::command]
pub async fn reorder_entries(
    ordered_ids: Vec<String>,
    moved_id: Option<String>,
    target_group: Option<String>,
    state: State<'_, AppState>,
) -> Result<Vec<EntrySummary>, VaultError> {
    state.reorder_entries(ordered_ids, moved_id, target_group).await
}
