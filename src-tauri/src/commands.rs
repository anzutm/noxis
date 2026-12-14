use tauri::{AppHandle, Emitter, State};
use zeroize::Zeroizing;

use crate::error::VaultError;
use crate::generator::{self, PasswordGenOptions};
use crate::state::{
    AppState, EntryDetail, EntrySummary, UpsertEntryInput, VAULT_LOCKED_EVENT, VaultLockedPayload,
    VaultStatus,
};

#[tauri::command]
pub fn vault_status(state: State<'_, AppState>) -> VaultStatus {
    state.status()
}

#[tauri::command]
pub async fn init_vault(
    master_password: String,
    state: State<'_, AppState>,
) -> Result<VaultStatus, VaultError> {
    let master_password = Zeroizing::new(master_password);
    state.init_vault(master_password).await
}

#[tauri::command]
pub async fn unlock_vault(
    master_password: String,
    state: State<'_, AppState>,
) -> Result<VaultStatus, VaultError> {
    let master_password = Zeroizing::new(master_password);
    state.unlock_vault(master_password).await
}

#[tauri::command]
pub fn lock_vault(app: AppHandle, state: State<'_, AppState>) {
    if state.lock() {
        let _ = app.emit(VAULT_LOCKED_EVENT, VaultLockedPayload { reason: "manual" });
    }
}

#[tauri::command]
pub fn touch_activity(state: State<'_, AppState>) {
    state.touch_activity();
}

#[tauri::command]
pub fn set_auto_lock_timeout(seconds: u64, state: State<'_, AppState>) {
    state.set_auto_lock_timeout(seconds);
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
