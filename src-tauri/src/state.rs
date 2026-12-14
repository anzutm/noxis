use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::error::VaultError;
use crate::vault::{self, Vault, VaultEntry};

/// Default idle auto-lock timeout in seconds (5 minutes). `0` disables auto-lock.
pub const DEFAULT_AUTO_LOCK_SECS: u64 = 300;

/// Tauri event name emitted whenever the vault transitions from unlocked to locked.
pub const VAULT_LOCKED_EVENT: &str = "vault-locked";

/// Payload emitted alongside [`VAULT_LOCKED_EVENT`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VaultLockedPayload {
    pub reason: &'static str,
}

/// High-level status of the vault and session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VaultStatus {
    pub exists: bool,
    pub unlocked: bool,
    pub entry_count: usize,
    pub auto_lock_secs: u64,
    pub clipboard_clear_secs: u64,
    pub close_to_tray: bool,
    pub groups: Vec<String>,
    pub vault_path: String,
}

/// Summary DTO for listing vault entries. Explicitly omits `password` and `notes`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EntrySummary {
    pub id: String,
    pub title: String,
    pub username: String,
    pub url: Option<String>,
    pub tags: Vec<String>,
    pub group: Option<String>,
    pub created_at: u64,
    pub updated_at: u64,
}

impl From<&VaultEntry> for EntrySummary {
    fn from(entry: &VaultEntry) -> Self {
        Self {
            id: entry.id.clone(),
            title: entry.title.clone(),
            username: entry.username.clone(),
            url: entry.url.clone(),
            tags: entry.tags.clone(),
            group: entry.group.clone(),
            created_at: entry.created_at,
            updated_at: entry.updated_at,
        }
    }
}

/// Full credential DTO returned only by `get_entry_secret`.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct EntryDetail {
    pub id: String,
    pub title: String,
    pub username: String,
    pub password: String,
    pub url: Option<String>,
    pub notes: Option<String>,
    pub tags: Vec<String>,
    pub group: Option<String>,
    pub created_at: u64,
    pub updated_at: u64,
}

impl From<&VaultEntry> for EntryDetail {
    fn from(entry: &VaultEntry) -> Self {
        Self {
            id: entry.id.clone(),
            title: entry.title.clone(),
            username: entry.username.clone(),
            password: entry.password.clone(),
            url: entry.url.clone(),
            notes: entry.notes.clone(),
            tags: entry.tags.clone(),
            group: entry.group.clone(),
            created_at: entry.created_at,
            updated_at: entry.updated_at,
        }
    }
}

impl fmt::Debug for EntryDetail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EntryDetail")
            .field("id", &self.id)
            .field("title", &self.title)
            .field("username", &self.username)
            .field("password", &"[REDACTED]")
            .field("url", &self.url)
            .field("notes", &self.notes.as_ref().map(|_| "[REDACTED]"))
            .field("tags", &self.tags)
            .field("group", &self.group)
            .field("created_at", &self.created_at)
            .field("updated_at", &self.updated_at)
            .finish()
    }
}

impl Zeroize for EntryDetail {
    fn zeroize(&mut self) {
        self.id.zeroize();
        self.title.zeroize();
        self.username.zeroize();
        self.password.zeroize();
        self.url.zeroize();
        self.notes.zeroize();
        self.tags.zeroize();
        self.group.zeroize();
        self.created_at.zeroize();
        self.updated_at.zeroize();
    }
}

impl Drop for EntryDetail {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for EntryDetail {}

/// Input DTO for creating (`id: None`) or updating (`id: Some(id)`) a vault entry.
#[derive(Clone, Deserialize)]
pub struct UpsertEntryInput {
    pub id: Option<String>,
    pub title: String,
    pub username: String,
    pub password: String,
    pub url: Option<String>,
    pub notes: Option<String>,
    pub tags: Vec<String>,
    #[serde(default)]
    pub group: Option<String>,
}

impl fmt::Debug for UpsertEntryInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UpsertEntryInput")
            .field("id", &self.id)
            .field("title", &self.title)
            .field("username", &self.username)
            .field("password", &"[REDACTED]")
            .field("url", &self.url)
            .field("notes", &self.notes.as_ref().map(|_| "[REDACTED]"))
            .field("tags", &self.tags)
            .field("group", &self.group)
            .finish()
    }
}

impl Zeroize for UpsertEntryInput {
    fn zeroize(&mut self) {
        self.id.zeroize();
        self.title.zeroize();
        self.username.zeroize();
        self.password.zeroize();
        self.url.zeroize();
        self.notes.zeroize();
        self.tags.zeroize();
        self.group.zeroize();
    }
}

impl Drop for UpsertEntryInput {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for UpsertEntryInput {}

struct UnlockedSession {
    vault: Vault,
    master_password: Zeroizing<Vec<u8>>,
}

struct SessionInner {
    vault_path: PathBuf,
    session: Option<UnlockedSession>,
    session_gen: u64,
    last_activity: Option<Instant>,
    auto_lock_secs: u64,
    close_to_tray: bool,
}

impl SessionInner {
    fn status(&self) -> VaultStatus {
        let (unlocked, entry_count, groups) = match &self.session {
            Some(s) => (true, s.vault.entries.len(), s.vault.groups.clone()),
            None => (false, 0, Vec::new()),
        };
        VaultStatus {
            exists: self.vault_path.exists(),
            unlocked,
            entry_count,
            auto_lock_secs: self.auto_lock_secs,
            clipboard_clear_secs: crate::clipboard::DEFAULT_CLIPBOARD_CLEAR_SECS,
            close_to_tray: self.close_to_tray,
            groups,
            vault_path: self.vault_path.to_string_lossy().into_owned(),
        }
    }
}

/// Thread-safe application state managed by Tauri and shared with the auto-lock watcher.
pub struct AppState {
    io_lock: tauri::async_runtime::Mutex<()>,
    inner: Mutex<SessionInner>,
}

impl AppState {
    /// Create a new [`AppState`] backed by `vault_path` with the default auto-lock timeout.
    pub fn new(vault_path: PathBuf) -> Self {
        Self::with_config(vault_path, DEFAULT_AUTO_LOCK_SECS, true)
    }

    /// Create a new [`AppState`] backed by `vault_path` with explicit initial preferences.
    pub fn with_config(vault_path: PathBuf, auto_lock_secs: u64, close_to_tray: bool) -> Self {
        Self {
            io_lock: tauri::async_runtime::Mutex::new(()),
            inner: Mutex::new(SessionInner {
                vault_path,
                session: None,
                session_gen: 0,
                last_activity: None,
                auto_lock_secs,
                close_to_tray,
            }),
        }
    }

    /// Create a new [`AppState`] using the platform default vault path.
    pub fn with_default_path() -> Result<Self, VaultError> {
        let vault_path = vault::default_vault_path()?;
        Ok(Self::new(vault_path))
    }

    /// Create a new [`AppState`] using the platform default vault path and explicit preferences.
    pub fn with_default_path_and_config(
        auto_lock_secs: u64,
        close_to_tray: bool,
    ) -> Result<Self, VaultError> {
        let vault_path = vault::default_vault_path()?;
        Ok(Self::with_config(vault_path, auto_lock_secs, close_to_tray))
    }

    fn lock_inner(&self) -> MutexGuard<'_, SessionInner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Return current vault existence, lock status, entry count, and auto-lock timeout.
    pub fn status(&self) -> VaultStatus {
        self.lock_inner().status()
    }

    /// Create a brand-new encrypted vault on disk and unlock it in RAM.
    pub async fn init_vault(
        &self,
        master_password: Zeroizing<String>,
    ) -> Result<VaultStatus, VaultError> {
        if master_password.is_empty() {
            return Err(VaultError::InvalidInput(
                "master password cannot be empty".to_string(),
            ));
        }

        let _io_guard = self.io_lock.lock().await;

        let (vault_path, expected_gen) = {
            let inner = self.lock_inner();
            (inner.vault_path.clone(), inner.session_gen)
        };

        let pw_bytes = Zeroizing::new(master_password.as_bytes().to_vec());
        let (created_vault, pw_bytes) =
            tauri::async_runtime::spawn_blocking(move || -> Result<_, VaultError> {
                let created = vault::create_vault(&vault_path, &pw_bytes)?;
                Ok((created, pw_bytes))
            })
            .await
            .map_err(|_| VaultError::CryptoError)??;

        let mut inner = self.lock_inner();
        if inner.session_gen != expected_gen {
            return Err(VaultError::VaultLocked);
        }

        inner.session_gen = inner.session_gen.wrapping_add(1);
        inner.session = Some(UnlockedSession {
            vault: created_vault,
            master_password: pw_bytes,
        });
        inner.last_activity = Some(Instant::now());
        Ok(inner.status())
    }

    /// Decrypt the vault from disk and install an unlocked session in RAM.
    pub async fn unlock_vault(
        &self,
        master_password: Zeroizing<String>,
    ) -> Result<VaultStatus, VaultError> {
        let _io_guard = self.io_lock.lock().await;

        let (vault_path, expected_gen) = {
            let inner = self.lock_inner();
            (inner.vault_path.clone(), inner.session_gen)
        };

        let pw_bytes = Zeroizing::new(master_password.as_bytes().to_vec());
        let (loaded_vault, pw_bytes) =
            tauri::async_runtime::spawn_blocking(move || -> Result<_, VaultError> {
                let loaded = vault::load_vault(&vault_path, &pw_bytes)?;
                Ok((loaded, pw_bytes))
            })
            .await
            .map_err(|_| VaultError::CryptoError)??;

        let mut inner = self.lock_inner();
        if inner.session_gen != expected_gen {
            return Err(VaultError::VaultLocked);
        }

        inner.session_gen = inner.session_gen.wrapping_add(1);
        inner.session = Some(UnlockedSession {
            vault: loaded_vault,
            master_password: pw_bytes,
        });
        inner.last_activity = Some(Instant::now());
        Ok(inner.status())
    }

    /// Immediately zeroize any unlocked RAM session and cancel any in-flight unlock/save.
    ///
    /// Returns `true` if an unlocked session was active prior to locking.
    pub fn lock(&self) -> bool {
        let mut inner = self.lock_inner();
        let was_unlocked = inner.session.take().is_some();
        inner.session_gen = inner.session_gen.wrapping_add(1);
        inner.last_activity = None;
        was_unlocked
    }

    /// Lock and zeroize the session if it is unlocked and idle time has reached `auto_lock_secs`.
    ///
    /// Returns `true` if the session was locked due to expiration.
    pub fn lock_if_expired(&self, now: Instant) -> bool {
        let mut inner = self.lock_inner();
        if inner.auto_lock_secs == 0 || inner.session.is_none() {
            return false;
        }
        let Some(last) = inner.last_activity else {
            return false;
        };

        if now.saturating_duration_since(last) >= Duration::from_secs(inner.auto_lock_secs) {
            inner.session.take();
            inner.session_gen = inner.session_gen.wrapping_add(1);
            inner.last_activity = None;
            return true;
        }

        false
    }

    /// Refresh the idle activity timestamp if the vault is currently unlocked.
    pub fn touch_activity(&self) {
        let mut inner = self.lock_inner();
        if inner.session.is_some() {
            inner.last_activity = Some(Instant::now());
        }
    }

    /// Update the auto-lock timeout in seconds (`0` disables auto-lock).
    pub fn set_auto_lock_timeout(&self, seconds: u64) {
        let mut inner = self.lock_inner();
        inner.auto_lock_secs = seconds;
        if inner.session.is_some() {
            inner.last_activity = Some(Instant::now());
        }
    }

    /// Return whether closing the main window hides it to the system tray.
    pub fn close_to_tray(&self) -> bool {
        self.lock_inner().close_to_tray
    }

    /// Update whether closing the main window hides it to the system tray.
    pub fn set_close_to_tray(&self, enabled: bool) {
        self.lock_inner().close_to_tray = enabled;
    }

    /// Return summaries of all vault entries (omitting passwords and notes).
    pub fn list_entries(&self) -> Result<Vec<EntrySummary>, VaultError> {
        let mut inner = self.lock_inner();
        let Some(session) = inner.session.as_ref() else {
            return Err(VaultError::VaultLocked);
        };
        let summaries = session.vault.entries.iter().map(EntrySummary::from).collect();
        inner.last_activity = Some(Instant::now());
        Ok(summaries)
    }

    /// Return full secret details for a single entry by ID.
    pub fn get_entry_secret(&self, id: &str) -> Result<EntryDetail, VaultError> {
        let mut inner = self.lock_inner();
        let Some(session) = inner.session.as_ref() else {
            return Err(VaultError::VaultLocked);
        };
        let detail = session
            .vault
            .entries
            .iter()
            .find(|e| e.id == id)
            .map(EntryDetail::from)
            .ok_or(VaultError::EntryNotFound)?;
        inner.last_activity = Some(Instant::now());
        Ok(detail)
    }

    /// Create (`id: None`) or update (`id: Some(id)`) an entry, saving atomically to disk
    /// before committing to RAM.
    pub async fn upsert_entry(
        &self,
        input: UpsertEntryInput,
    ) -> Result<EntrySummary, VaultError> {
        if input.title.trim().is_empty() {
            return Err(VaultError::InvalidInput(
                "entry title cannot be empty".to_string(),
            ));
        }

        let _io_guard = self.io_lock.lock().await;

        let (vault_path, expected_gen, mut candidate_vault, candidate_pw, summary) = {
            let mut inner = self.lock_inner();
            let Some(session) = inner.session.as_ref() else {
                return Err(VaultError::VaultLocked);
            };

            let mut candidate = session.vault.clone();
            let pw = session.master_password.clone();
            let path = inner.vault_path.clone();
            let session_gen = inner.session_gen;
            let now = vault::current_unix_timestamp();

            let normalized_group =
                normalize_group_for_vault(input.group.as_deref(), &mut candidate.groups);

            let summary = match input.id.as_deref() {
                Some(target_id) => {
                    let entry = candidate
                        .entries
                        .iter_mut()
                        .find(|e| e.id == target_id)
                        .ok_or(VaultError::EntryNotFound)?;
                    entry.title = input.title.clone();
                    entry.username = input.username.clone();
                    entry.password = input.password.clone();
                    entry.url = input.url.clone();
                    entry.notes = input.notes.clone();
                    entry.tags = input.tags.clone();
                    entry.group = normalized_group;
                    entry.updated_at = now;
                    let summary = EntrySummary::from(&*entry);
                    candidate.updated_at = now;
                    summary
                }
                None => {
                    let mut entry = VaultEntry::new(
                        input.title.clone(),
                        input.username.clone(),
                        input.password.clone(),
                        input.url.clone(),
                        input.notes.clone(),
                        input.tags.clone(),
                    )?;
                    entry.group = normalized_group;
                    let summary = EntrySummary::from(&entry);
                    candidate.entries.push(entry);
                    candidate.updated_at = now;
                    summary
                }
            };

            inner.last_activity = Some(Instant::now());
            (path, session_gen, candidate, pw, summary)
        };

        candidate_vault =
            tauri::async_runtime::spawn_blocking(move || -> Result<Vault, VaultError> {
                vault::save_vault(&vault_path, &candidate_vault, &candidate_pw)?;
                Ok(candidate_vault)
            })
            .await
            .map_err(|_| VaultError::CryptoError)??;

        let mut inner = self.lock_inner();
        if inner.session_gen != expected_gen {
            return Err(VaultError::VaultLocked);
        }
        let Some(session) = inner.session.as_mut() else {
            return Err(VaultError::VaultLocked);
        };
        session.vault = candidate_vault;
        inner.last_activity = Some(Instant::now());
        Ok(summary)
    }

    /// Delete an entry by ID, saving atomically to disk before committing to RAM.
    pub async fn delete_entry(&self, id: String) -> Result<(), VaultError> {
        let _io_guard = self.io_lock.lock().await;

        let (vault_path, expected_gen, mut candidate_vault, candidate_pw) = {
            let mut inner = self.lock_inner();
            let Some(session) = inner.session.as_ref() else {
                return Err(VaultError::VaultLocked);
            };

            let pos = session
                .vault
                .entries
                .iter()
                .position(|e| e.id == id)
                .ok_or(VaultError::EntryNotFound)?;

            let mut candidate = session.vault.clone();
            candidate.entries.remove(pos);
            candidate.updated_at = vault::current_unix_timestamp();

            let pw = session.master_password.clone();
            let path = inner.vault_path.clone();
            let session_gen = inner.session_gen;

            inner.last_activity = Some(Instant::now());
            (path, session_gen, candidate, pw)
        };

        candidate_vault =
            tauri::async_runtime::spawn_blocking(move || -> Result<Vault, VaultError> {
                vault::save_vault(&vault_path, &candidate_vault, &candidate_pw)?;
                Ok(candidate_vault)
            })
            .await
            .map_err(|_| VaultError::CryptoError)??;

        let mut inner = self.lock_inner();
        if inner.session_gen != expected_gen {
            return Err(VaultError::VaultLocked);
        }
        let Some(session) = inner.session.as_mut() else {
            return Err(VaultError::VaultLocked);
        };
        session.vault = candidate_vault;
        inner.last_activity = Some(Instant::now());
        Ok(())
    }

    /// Verify `current_password` in constant time, re-encrypt and save the vault under
    /// `new_password` disk-first, then update the in-memory session password.
    pub async fn change_master_password(
        &self,
        current_password: Zeroizing<String>,
        new_password: Zeroizing<String>,
    ) -> Result<(), VaultError> {
        if new_password.is_empty() {
            return Err(VaultError::InvalidInput(
                "new master password cannot be empty".to_string(),
            ));
        }

        let _io_guard = self.io_lock.lock().await;

        let (vault_path, expected_gen, candidate_vault, new_pw_bytes) = {
            let mut inner = self.lock_inner();
            let Some(session) = inner.session.as_ref() else {
                return Err(VaultError::VaultLocked);
            };

            if !constant_time_eq(
                current_password.as_bytes(),
                session.master_password.as_slice(),
            ) {
                return Err(VaultError::WrongPasswordOrCorrupted);
            }

            let mut candidate = session.vault.clone();
            candidate.updated_at = vault::current_unix_timestamp();
            let new_pw = Zeroizing::new(new_password.as_bytes().to_vec());
            let path = inner.vault_path.clone();
            let session_gen = inner.session_gen;

            inner.last_activity = Some(Instant::now());
            (path, session_gen, candidate, new_pw)
        };

        let (saved_vault, new_pw_bytes) =
            tauri::async_runtime::spawn_blocking(move || -> Result<_, VaultError> {
                vault::save_vault(&vault_path, &candidate_vault, &new_pw_bytes)?;
                Ok((candidate_vault, new_pw_bytes))
            })
            .await
            .map_err(|_| VaultError::CryptoError)??;

        let mut inner = self.lock_inner();
        if inner.session_gen != expected_gen {
            return Err(VaultError::VaultLocked);
        }
        let Some(session) = inner.session.as_mut() else {
            return Err(VaultError::VaultLocked);
        };
        session.vault = saved_vault;
        session.master_password = new_pw_bytes;
        inner.last_activity = Some(Instant::now());
        Ok(())
    }

    /// Create a new custom group, saving atomically disk-first.
    pub async fn create_group(&self, name: String) -> Result<Vec<String>, VaultError> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(VaultError::InvalidInput(
                "group name cannot be empty".to_string(),
            ));
        }
        if trimmed.eq_ignore_ascii_case("other") {
            return Err(VaultError::InvalidInput(
                "\"Other\" is reserved for ungrouped entries".to_string(),
            ));
        }

        let _io_guard = self.io_lock.lock().await;

        let (vault_path, expected_gen, mut candidate_vault, candidate_pw) = {
            let mut inner = self.lock_inner();
            let Some(session) = inner.session.as_ref() else {
                return Err(VaultError::VaultLocked);
            };

            if session
                .vault
                .groups
                .iter()
                .any(|g| g.eq_ignore_ascii_case(trimmed))
            {
                return Err(VaultError::InvalidInput(
                    "a group with this name already exists".to_string(),
                ));
            }

            let mut candidate = session.vault.clone();
            candidate.groups.push(trimmed.to_string());
            candidate.updated_at = vault::current_unix_timestamp();

            let pw = session.master_password.clone();
            let path = inner.vault_path.clone();
            let session_gen = inner.session_gen;
            inner.last_activity = Some(Instant::now());
            (path, session_gen, candidate, pw)
        };

        candidate_vault =
            tauri::async_runtime::spawn_blocking(move || -> Result<Vault, VaultError> {
                vault::save_vault(&vault_path, &candidate_vault, &candidate_pw)?;
                Ok(candidate_vault)
            })
            .await
            .map_err(|_| VaultError::CryptoError)??;

        let mut inner = self.lock_inner();
        if inner.session_gen != expected_gen {
            return Err(VaultError::VaultLocked);
        }
        let Some(session) = inner.session.as_mut() else {
            return Err(VaultError::VaultLocked);
        };
        let groups = candidate_vault.groups.clone();
        session.vault = candidate_vault;
        inner.last_activity = Some(Instant::now());
        Ok(groups)
    }

    /// Rename an existing custom group and update all matching entries, saving atomically disk-first.
    pub async fn rename_group(
        &self,
        old_name: String,
        new_name: String,
    ) -> Result<Vec<String>, VaultError> {
        let trimmed_new = new_name.trim();
        if trimmed_new.is_empty() {
            return Err(VaultError::InvalidInput(
                "group name cannot be empty".to_string(),
            ));
        }
        if trimmed_new.eq_ignore_ascii_case("other") {
            return Err(VaultError::InvalidInput(
                "\"Other\" is reserved for ungrouped entries".to_string(),
            ));
        }

        let _io_guard = self.io_lock.lock().await;

        let (vault_path, expected_gen, mut candidate_vault, candidate_pw) = {
            let mut inner = self.lock_inner();
            let Some(session) = inner.session.as_ref() else {
                return Err(VaultError::VaultLocked);
            };

            let idx = session
                .vault
                .groups
                .iter()
                .position(|g| g == &old_name)
                .ok_or_else(|| VaultError::InvalidInput("group not found".to_string()))?;

            if session
                .vault
                .groups
                .iter()
                .enumerate()
                .any(|(i, g)| i != idx && g.eq_ignore_ascii_case(trimmed_new))
            {
                return Err(VaultError::InvalidInput(
                    "a group with this name already exists".to_string(),
                ));
            }

            let mut candidate = session.vault.clone();
            candidate.groups[idx] = trimmed_new.to_string();
            for entry in &mut candidate.entries {
                if entry.group.as_deref() == Some(old_name.as_str()) {
                    entry.group = Some(trimmed_new.to_string());
                }
            }
            candidate.updated_at = vault::current_unix_timestamp();

            let pw = session.master_password.clone();
            let path = inner.vault_path.clone();
            let session_gen = inner.session_gen;
            inner.last_activity = Some(Instant::now());
            (path, session_gen, candidate, pw)
        };

        candidate_vault =
            tauri::async_runtime::spawn_blocking(move || -> Result<Vault, VaultError> {
                vault::save_vault(&vault_path, &candidate_vault, &candidate_pw)?;
                Ok(candidate_vault)
            })
            .await
            .map_err(|_| VaultError::CryptoError)??;

        let mut inner = self.lock_inner();
        if inner.session_gen != expected_gen {
            return Err(VaultError::VaultLocked);
        }
        let Some(session) = inner.session.as_mut() else {
            return Err(VaultError::VaultLocked);
        };
        let groups = candidate_vault.groups.clone();
        session.vault = candidate_vault;
        inner.last_activity = Some(Instant::now());
        Ok(groups)
    }

    /// Delete a custom group and move all its entries safely into `Other` (`group: None`).
    pub async fn delete_group(&self, name: String) -> Result<Vec<String>, VaultError> {
        let _io_guard = self.io_lock.lock().await;

        let (vault_path, expected_gen, mut candidate_vault, candidate_pw) = {
            let mut inner = self.lock_inner();
            let Some(session) = inner.session.as_ref() else {
                return Err(VaultError::VaultLocked);
            };

            let idx = session
                .vault
                .groups
                .iter()
                .position(|g| g == &name)
                .ok_or_else(|| VaultError::InvalidInput("group not found".to_string()))?;

            let mut candidate = session.vault.clone();
            candidate.groups.remove(idx);
            for entry in &mut candidate.entries {
                if entry.group.as_deref() == Some(name.as_str()) {
                    entry.group = None;
                }
            }
            candidate.updated_at = vault::current_unix_timestamp();

            let pw = session.master_password.clone();
            let path = inner.vault_path.clone();
            let session_gen = inner.session_gen;
            inner.last_activity = Some(Instant::now());
            (path, session_gen, candidate, pw)
        };

        candidate_vault =
            tauri::async_runtime::spawn_blocking(move || -> Result<Vault, VaultError> {
                vault::save_vault(&vault_path, &candidate_vault, &candidate_pw)?;
                Ok(candidate_vault)
            })
            .await
            .map_err(|_| VaultError::CryptoError)??;

        let mut inner = self.lock_inner();
        if inner.session_gen != expected_gen {
            return Err(VaultError::VaultLocked);
        }
        let Some(session) = inner.session.as_mut() else {
            return Err(VaultError::VaultLocked);
        };
        let groups = candidate_vault.groups.clone();
        session.vault = candidate_vault;
        inner.last_activity = Some(Instant::now());
        Ok(groups)
    }

    /// Reorder all entries according to `ordered_ids` (must be an exact permutation) and
    /// optionally move `moved_id` into `target_group` (`None` = `"Other"`), saving disk-first.
    pub async fn reorder_entries(
        &self,
        ordered_ids: Vec<String>,
        moved_id: Option<String>,
        target_group: Option<String>,
    ) -> Result<Vec<EntrySummary>, VaultError> {
        let _io_guard = self.io_lock.lock().await;

        let (vault_path, expected_gen, mut candidate_vault, candidate_pw) = {
            let mut inner = self.lock_inner();
            let Some(session) = inner.session.as_ref() else {
                return Err(VaultError::VaultLocked);
            };

            if ordered_ids.len() != session.vault.entries.len() {
                return Err(VaultError::InvalidInput(
                    "ordered_ids must contain every entry exactly once".to_string(),
                ));
            }

            let mut seen = HashSet::with_capacity(ordered_ids.len());
            for id in &ordered_ids {
                if !seen.insert(id.as_str()) {
                    return Err(VaultError::InvalidInput(
                        "ordered_ids contains duplicate entry IDs".to_string(),
                    ));
                }
            }

            let mut candidate = session.vault.clone();
            let mut by_id: HashMap<String, VaultEntry> = candidate
                .entries
                .drain(..)
                .map(|e| (e.id.clone(), e))
                .collect();

            let now = vault::current_unix_timestamp();
            let normalized_target = if moved_id.is_some() {
                normalize_group_for_vault(target_group.as_deref(), &mut candidate.groups)
            } else {
                None
            };

            let mut reordered = Vec::with_capacity(ordered_ids.len());
            for id in &ordered_ids {
                let mut entry = by_id.remove(id).ok_or_else(|| {
                    VaultError::InvalidInput("ordered_ids contains an unknown entry ID".to_string())
                })?;
                if moved_id.as_deref() == Some(id.as_str()) {
                    entry.group = normalized_target.clone();
                    entry.updated_at = now;
                }
                reordered.push(entry);
            }

            candidate.entries = reordered;
            candidate.updated_at = now;

            let pw = session.master_password.clone();
            let path = inner.vault_path.clone();
            let session_gen = inner.session_gen;
            inner.last_activity = Some(Instant::now());
            (path, session_gen, candidate, pw)
        };

        candidate_vault =
            tauri::async_runtime::spawn_blocking(move || -> Result<Vault, VaultError> {
                vault::save_vault(&vault_path, &candidate_vault, &candidate_pw)?;
                Ok(candidate_vault)
            })
            .await
            .map_err(|_| VaultError::CryptoError)??;

        let mut inner = self.lock_inner();
        if inner.session_gen != expected_gen {
            return Err(VaultError::VaultLocked);
        }
        let Some(session) = inner.session.as_mut() else {
            return Err(VaultError::VaultLocked);
        };
        let summaries = candidate_vault
            .entries
            .iter()
            .map(EntrySummary::from)
            .collect();
        session.vault = candidate_vault;
        inner.last_activity = Some(Instant::now());
        Ok(summaries)
    }
}

/// Trim group name, map empty or `"Other"` (case-insensitive) to `None`, reuse canonical
/// casing if the group already exists, or append it to `groups`.
fn normalize_group_for_vault(raw: Option<&str>, groups: &mut Vec<String>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("other") {
        return None;
    }
    if let Some(existing) = groups.iter().find(|g| g.eq_ignore_ascii_case(trimmed)) {
        return Some(existing.clone());
    }
    groups.push(trimmed.to_string());
    Some(trimmed.to_string())
}

/// Pure-Rust constant-time byte slice equality check without timing short-circuits.
pub(crate) fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = a.len() ^ b.len();
    let max_len = a.len().max(b.len());
    for i in 0..max_len {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        diff |= (x ^ y) as usize;
    }
    std::hint::black_box(diff) == 0
}

/// Start the background auto-lock watcher thread tied to the Tauri application handle.
pub fn spawn_auto_lock_watcher(app_handle: AppHandle) {
    let _ = std::thread::Builder::new()
        .name("noxis-auto-lock".to_string())
        .spawn(move || loop {
            std::thread::sleep(Duration::from_secs(1));
            let expired = app_handle
                .state::<AppState>()
                .lock_if_expired(Instant::now());
            if expired {
                crate::tray::sync_tray_state(&app_handle, false);
                let _ = app_handle.emit(
                    VAULT_LOCKED_EVENT,
                    VaultLockedPayload {
                        reason: "auto_lock",
                    },
                );
                let _ = app_handle
                    .state::<crate::clipboard::ClipboardState>()
                    .smart_clear_sync(None, "vault_locked", Some(&app_handle));
            }
        });
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::crypto;

    struct TempDirGuard {
        path: PathBuf,
    }

    impl TempDirGuard {
        fn new(label: &str) -> Self {
            let suffix: [u8; 8] = crypto::fill_random().expect("CSPRNG should work");
            let mut hex = String::with_capacity(16);
            for b in suffix {
                hex.push_str(&format!("{b:02x}"));
            }
            let path = std::env::temp_dir().join(format!("noxis-state-test-{label}-{hex}"));
            fs::create_dir_all(&path).expect("should create temp test directory");
            Self { path }
        }

        fn vault_path(&self) -> PathBuf {
            self.path.join("vault.enc")
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn full_session_lifecycle_and_secret_isolation() {
        let dir = TempDirGuard::new("lifecycle");
        let state = AppState::new(dir.vault_path());

        let initial = state.status();
        assert_eq!(
            initial,
            VaultStatus {
                exists: false,
                unlocked: false,
                entry_count: 0,
                auto_lock_secs: DEFAULT_AUTO_LOCK_SECS,
                clipboard_clear_secs: crate::clipboard::DEFAULT_CLIPBOARD_CLEAR_SECS,
                close_to_tray: true,
                groups: vec![],
                vault_path: dir.vault_path().to_string_lossy().into_owned(),
            }
        );

        tauri::async_runtime::block_on(async {
            // Empty password rejected on init.
            assert!(matches!(
                state.init_vault(Zeroizing::new(String::new())).await,
                Err(VaultError::InvalidInput(_))
            ));

            // Init succeeds and unlocks session.
            let status = state
                .init_vault(Zeroizing::new("master-pass-1".to_string()))
                .await
                .expect("init_vault should succeed");
            assert!(status.exists);
            assert!(status.unlocked);
            assert_eq!(status.entry_count, 0);

            // Lock clears session and rejects authenticated reads.
            assert!(state.lock());
            assert!(!state.lock());
            assert!(matches!(state.list_entries(), Err(VaultError::VaultLocked)));
            assert!(matches!(
                state.get_entry_secret("missing"),
                Err(VaultError::VaultLocked)
            ));

            // Wrong password rejected; right password unlocks.
            assert!(matches!(
                state
                    .unlock_vault(Zeroizing::new("wrong-pass".to_string()))
                    .await,
                Err(VaultError::WrongPasswordOrCorrupted)
            ));
            let unlocked = state
                .unlock_vault(Zeroizing::new("master-pass-1".to_string()))
                .await
                .expect("unlock should succeed");
            assert!(unlocked.unlocked);

            // Reject whitespace-only title.
            assert!(matches!(
                state
                    .upsert_entry(UpsertEntryInput {
                        id: None,
                        title: "   ".to_string(),
                        username: "u".to_string(),
                        password: "p".to_string(),
                        url: None,
                        notes: None,
                        tags: vec![],
                        group: None,
                    })
                    .await,
                Err(VaultError::InvalidInput(_))
            ));

            // Create entry.
            let created = state
                .upsert_entry(UpsertEntryInput {
                    id: None,
                    title: "GitHub".to_string(),
                    username: "octocat".to_string(),
                    password: "gh-secret-password".to_string(),
                    url: Some("https://github.com".to_string()),
                    notes: Some("private-recovery-codes".to_string()),
                    tags: vec!["dev".to_string()],
                    group: None,
                })
                .await
                .expect("create upsert should succeed");

            // EntrySummary JSON must not contain password or notes.
            let summary_json =
                serde_json::to_value(&created).expect("EntrySummary should serialize");
            assert!(summary_json.get("password").is_none());
            assert!(summary_json.get("notes").is_none());
            assert_eq!(summary_json["title"], "GitHub");

            let entries = state.list_entries().expect("list_entries should succeed");
            assert_eq!(entries.len(), 1);
            assert_eq!(entries[0], created);

            let detail = state
                .get_entry_secret(&created.id)
                .expect("get_entry_secret should succeed");
            assert_eq!(detail.password, "gh-secret-password");
            assert_eq!(detail.notes.as_deref(), Some("private-recovery-codes"));
            let debug_detail = format!("{detail:?}");
            assert!(!debug_detail.contains("gh-secret-password"));
            assert!(!debug_detail.contains("private-recovery-codes"));

            // Update existing entry: preserves created_at.
            let updated = state
                .upsert_entry(UpsertEntryInput {
                    id: Some(created.id.clone()),
                    title: "GitHub Enterprise".to_string(),
                    username: "octocat-work".to_string(),
                    password: "new-gh-password".to_string(),
                    url: Some("https://ghe.example".to_string()),
                    notes: None,
                    tags: vec!["work".to_string()],
                    group: None,
                })
                .await
                .expect("update upsert should succeed");
            assert_eq!(updated.id, created.id);
            assert_eq!(updated.created_at, created.created_at);
            assert!(updated.updated_at >= created.updated_at);
            assert_eq!(updated.title, "GitHub Enterprise");

            // Updating unknown ID returns EntryNotFound.
            assert!(matches!(
                state
                    .upsert_entry(UpsertEntryInput {
                        id: Some("nonexistent-id".to_string()),
                        title: "Ghost".to_string(),
                        username: "x".to_string(),
                        password: "y".to_string(),
                        url: None,
                        notes: None,
                        tags: vec![],
                        group: None,
                    })
                    .await,
                Err(VaultError::EntryNotFound)
            ));

            // Delete missing ID returns EntryNotFound; valid delete persists.
            assert!(matches!(
                state.delete_entry("nonexistent-id".to_string()).await,
                Err(VaultError::EntryNotFound)
            ));
            state
                .delete_entry(created.id.clone())
                .await
                .expect("delete_entry should succeed");
            assert!(state.list_entries().expect("list should work").is_empty());

            // Lock and re-unlock from disk confirms persistence.
            assert!(state.lock());
            let reopened = state
                .unlock_vault(Zeroizing::new("master-pass-1".to_string()))
                .await
                .expect("re-unlock should succeed");
            assert_eq!(reopened.entry_count, 0);
        });
    }

    #[test]
    fn change_master_password_verifies_and_persists() {
        let dir = TempDirGuard::new("change-pw");
        let state = AppState::new(dir.vault_path());

        tauri::async_runtime::block_on(async {
            state
                .init_vault(Zeroizing::new("old-password".to_string()))
                .await
                .expect("init should succeed");

            let created = state
                .upsert_entry(UpsertEntryInput {
                    id: None,
                    title: "Mail".to_string(),
                    username: "alice".to_string(),
                    password: "mail-secret".to_string(),
                    url: None,
                    notes: None,
                    tags: vec![],
                    group: None,
                })
                .await
                .expect("upsert should succeed");

            // Wrong current password rejected.
            assert!(matches!(
                state
                    .change_master_password(
                        Zeroizing::new("not-old-password".to_string()),
                        Zeroizing::new("new-password".to_string()),
                    )
                    .await,
                Err(VaultError::WrongPasswordOrCorrupted)
            ));

            // Empty new password rejected.
            assert!(matches!(
                state
                    .change_master_password(
                        Zeroizing::new("old-password".to_string()),
                        Zeroizing::new(String::new()),
                    )
                    .await,
                Err(VaultError::InvalidInput(_))
            ));

            // Valid change persists to disk and updates RAM password.
            state
                .change_master_password(
                    Zeroizing::new("old-password".to_string()),
                    Zeroizing::new("new-password".to_string()),
                )
                .await
                .expect("change_master_password should succeed");

            state.lock();

            assert!(matches!(
                state
                    .unlock_vault(Zeroizing::new("old-password".to_string()))
                    .await,
                Err(VaultError::WrongPasswordOrCorrupted)
            ));

            let status = state
                .unlock_vault(Zeroizing::new("new-password".to_string()))
                .await
                .expect("unlock with new password should succeed");
            assert_eq!(status.entry_count, 1);

            let detail = state
                .get_entry_secret(&created.id)
                .expect("entry should survive password change");
            assert_eq!(detail.password, "mail-secret");
        });
    }

    #[test]
    fn disk_first_consistency_on_save_failure() {
        let dir = TempDirGuard::new("disk-first");
        let vault_path = dir.vault_path();
        let state = AppState::new(vault_path.clone());

        tauri::async_runtime::block_on(async {
            state
                .init_vault(Zeroizing::new("original-pass".to_string()))
                .await
                .expect("init should succeed");

            let existing = state
                .upsert_entry(UpsertEntryInput {
                    id: None,
                    title: "Initial".to_string(),
                    username: "bob".to_string(),
                    password: "initial-secret".to_string(),
                    url: None,
                    notes: None,
                    tags: vec![],
                    group: None,
                })
                .await
                .expect("initial upsert should succeed");

            // Replace vault file with a directory so save_vault's atomic rename fails.
            fs::remove_file(&vault_path).expect("should remove vault file");
            fs::create_dir(&vault_path).expect("should create blocking directory");

            // Failed upsert must leave RAM unchanged.
            assert!(matches!(
                state
                    .upsert_entry(UpsertEntryInput {
                        id: None,
                        title: "ShouldFail".to_string(),
                        username: "x".to_string(),
                        password: "y".to_string(),
                        url: None,
                        notes: None,
                        tags: vec![],
                        group: None,
                    })
                    .await,
                Err(VaultError::IoError(_))
            ));
            let entries = state.list_entries().expect("list should still work");
            assert_eq!(entries.len(), 1);
            assert_eq!(entries[0].id, existing.id);

            // Failed delete must leave RAM unchanged.
            assert!(matches!(
                state.delete_entry(existing.id.clone()).await,
                Err(VaultError::IoError(_))
            ));
            assert_eq!(state.list_entries().expect("list should still work").len(), 1);

            // Failed change_master_password must leave RAM password unchanged.
            assert!(matches!(
                state
                    .change_master_password(
                        Zeroizing::new("original-pass".to_string()),
                        Zeroizing::new("new-pass-should-not-commit".to_string()),
                    )
                    .await,
                Err(VaultError::IoError(_))
            ));

            // Remove blocking directory and verify original-pass is still the active RAM password.
            fs::remove_dir(&vault_path).expect("should remove blocking directory");
            state
                .change_master_password(
                    Zeroizing::new("original-pass".to_string()),
                    Zeroizing::new("confirmed-new-pass".to_string()),
                )
                .await
                .expect("original password must still be active after failed save");
        });
    }

    #[test]
    fn auto_lock_expiration_and_activity_refresh() {
        let dir = TempDirGuard::new("auto-lock");
        let state = AppState::new(dir.vault_path());

        tauri::async_runtime::block_on(async {
            state
                .init_vault(Zeroizing::new("auto-lock-pass".to_string()))
                .await
                .expect("init should succeed");

            state.set_auto_lock_timeout(60);
            let base = {
                let inner = state.lock_inner();
                inner.last_activity.expect("last_activity should be set")
            };

            assert!(!state.lock_if_expired(base + Duration::from_secs(59)));
            assert!(state.status().unlocked);

            assert!(state.lock_if_expired(base + Duration::from_secs(60)));
            assert!(!state.status().unlocked);
            assert!(matches!(state.list_entries(), Err(VaultError::VaultLocked)));

            // Re-unlock and verify timeout=0 disables auto-lock.
            state
                .unlock_vault(Zeroizing::new("auto-lock-pass".to_string()))
                .await
                .expect("unlock should succeed");
            state.set_auto_lock_timeout(0);
            let base2 = Instant::now();
            assert!(!state.lock_if_expired(base2 + Duration::from_secs(10_000)));
            assert!(state.status().unlocked);

            // Verify touch_activity updates last_activity cleanly.
            state.set_auto_lock_timeout(60);
            state.touch_activity();
            let refreshed = {
                let inner = state.lock_inner();
                inner.last_activity.expect("last_activity should be set")
            };
            assert!(refreshed >= base2);
        });
    }

    #[test]
    fn custom_groups_crud_and_other_fallback() {
        let dir = TempDirGuard::new("groups-crud");
        let state = AppState::new(dir.vault_path());

        tauri::async_runtime::block_on(async {
            state
                .init_vault(Zeroizing::new("groups-pass".to_string()))
                .await
                .expect("init should succeed");

            // Invalid group names rejected.
            assert!(matches!(
                state.create_group("   ".to_string()).await,
                Err(VaultError::InvalidInput(_))
            ));
            assert!(matches!(
                state.create_group("Other".to_string()).await,
                Err(VaultError::InvalidInput(_))
            ));
            assert!(matches!(
                state.create_group("other".to_string()).await,
                Err(VaultError::InvalidInput(_))
            ));

            // Create custom groups and reject case-insensitive duplicates.
            let g1 = state
                .create_group("Google".to_string())
                .await
                .expect("create Google should succeed");
            assert_eq!(g1, vec!["Google".to_string()]);
            assert!(matches!(
                state.create_group("google".to_string()).await,
                Err(VaultError::InvalidInput(_))
            ));

            let g2 = state
                .create_group("Work".to_string())
                .await
                .expect("create Work should succeed");
            assert_eq!(g2, vec!["Google".to_string(), "Work".to_string()]);

            // Create entry inside Google group.
            let entry = state
                .upsert_entry(UpsertEntryInput {
                    id: None,
                    title: "Gmail".to_string(),
                    username: "alice@gmail.com".to_string(),
                    password: "pw".to_string(),
                    url: None,
                    notes: None,
                    tags: vec![],
                    group: Some("Google".to_string()),
                })
                .await
                .expect("upsert in group should succeed");
            assert_eq!(entry.group.as_deref(), Some("Google"));

            // Rename group updates both Vault.groups and matching entry.
            let renamed = state
                .rename_group("Google".to_string(), "Google Personal".to_string())
                .await
                .expect("rename should succeed");
            assert_eq!(
                renamed,
                vec!["Google Personal".to_string(), "Work".to_string()]
            );
            let entries = state.list_entries().expect("list should succeed");
            assert_eq!(entries[0].group.as_deref(), Some("Google Personal"));

            // Delete group moves entries safely into Other (group = None) without deleting them.
            let after_del = state
                .delete_group("Google Personal".to_string())
                .await
                .expect("delete_group should succeed");
            assert_eq!(after_del, vec!["Work".to_string()]);

            state.lock();
            let status = state
                .unlock_vault(Zeroizing::new("groups-pass".to_string()))
                .await
                .expect("unlock should succeed");
            assert_eq!(status.groups, vec!["Work".to_string()]);
            let reloaded = state.list_entries().expect("list should succeed");
            assert_eq!(reloaded.len(), 1);
            assert_eq!(reloaded[0].group, None);
        });
    }

    #[test]
    fn reorder_entries_persists_order_and_group_move() {
        let dir = TempDirGuard::new("reorder");
        let state = AppState::new(dir.vault_path());

        tauri::async_runtime::block_on(async {
            state
                .init_vault(Zeroizing::new("reorder-pass".to_string()))
                .await
                .expect("init should succeed");
            state
                .create_group("Social".to_string())
                .await
                .expect("create Social should succeed");

            let a = state
                .upsert_entry(UpsertEntryInput {
                    id: None,
                    title: "Alpha".to_string(),
                    username: "a".to_string(),
                    password: "p".to_string(),
                    url: None,
                    notes: None,
                    tags: vec![],
                    group: None,
                })
                .await
                .expect("create A");
            let b = state
                .upsert_entry(UpsertEntryInput {
                    id: None,
                    title: "Beta".to_string(),
                    username: "b".to_string(),
                    password: "p".to_string(),
                    url: None,
                    notes: None,
                    tags: vec![],
                    group: None,
                })
                .await
                .expect("create B");
            let c = state
                .upsert_entry(UpsertEntryInput {
                    id: None,
                    title: "Gamma".to_string(),
                    username: "c".to_string(),
                    password: "p".to_string(),
                    url: None,
                    notes: None,
                    tags: vec![],
                    group: Some("Social".to_string()),
                })
                .await
                .expect("create C");

            // Invalid permutations rejected.
            assert!(matches!(
                state
                    .reorder_entries(vec![a.id.clone(), b.id.clone()], None, None)
                    .await,
                Err(VaultError::InvalidInput(_))
            ));
            assert!(matches!(
                state
                    .reorder_entries(vec![a.id.clone(), a.id.clone(), c.id.clone()], None, None)
                    .await,
                Err(VaultError::InvalidInput(_))
            ));
            assert!(matches!(
                state
                    .reorder_entries(
                        vec![a.id.clone(), b.id.clone(), "unknown".to_string()],
                        None,
                        None
                    )
                    .await,
                Err(VaultError::InvalidInput(_))
            ));

            // Reorder [C, B, A] and move B into Social.
            let updated = state
                .reorder_entries(
                    vec![c.id.clone(), b.id.clone(), a.id.clone()],
                    Some(b.id.clone()),
                    Some("Social".to_string()),
                )
                .await
                .expect("reorder should succeed");
            assert_eq!(
                updated.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
                vec![c.id.as_str(), b.id.as_str(), a.id.as_str()]
            );
            assert_eq!(updated[1].group.as_deref(), Some("Social"));

            // Move C back to Other (target_group = None).
            let moved_other = state
                .reorder_entries(
                    vec![b.id.clone(), a.id.clone(), c.id.clone()],
                    Some(c.id.clone()),
                    None,
                )
                .await
                .expect("move to Other should succeed");
            assert_eq!(moved_other[2].group, None);

            // Persist across lock & unlock.
            state.lock();
            state
                .unlock_vault(Zeroizing::new("reorder-pass".to_string()))
                .await
                .expect("re-unlock should succeed");
            let persisted = state.list_entries().expect("list should succeed");
            assert_eq!(
                persisted.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
                vec![b.id.as_str(), a.id.as_str(), c.id.as_str()]
            );
            assert_eq!(persisted[0].group.as_deref(), Some("Social"));
            assert_eq!(persisted[1].group, None);
            assert_eq!(persisted[2].group, None);
        });
    }
}
