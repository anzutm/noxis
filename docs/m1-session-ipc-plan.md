# Stage 2 (m1): In-Memory Session, Auto-Lock, Password Generator & Tauri IPC — Implementation Plan

## Scope & Boundaries

This plan covers **Stage 2 (`m1`)** of Noxis: structured IPC error serialization, a CSPRNG password generator, thread-safe in-memory vault session state with idle auto-lock, and the Tauri v2 IPC command surface under `src-tauri/src/`.

- **In scope (`m1`):**
  - `src-tauri/src/crypto.rs` (uses `pub(crate) fn fill_random` so `generator.rs` reuses the OS CSPRNG helper cleanly)
  - `src-tauri/src/error.rs` (extend `VaultError` + structured `{ code, message }` `Serialize` impl)
  - `src-tauri/src/generator.rs` (CSPRNG password generator)
  - `src-tauri/src/state.rs` (`AppState`, `UnlockedSession`, DTOs, disk-first async mutations, auto-lock logic & watcher)
  - `src-tauri/src/commands.rs` (12 Tauri IPC commands)
  - `src-tauri/src/lib.rs` (remove `greet`, register modules, manage `AppState`, start auto-lock watcher in `.setup(...)`, register command handler)
- **Out of scope:** Frontend files (`src/`, `index.html`, `package.json`), `tauri.conf.json`, clipboard (`wl-copy`), and system tray integration.
- **Dependencies:** **Zero changes** to `src-tauri/Cargo.toml` or `src-tauri/Cargo.lock`. Verified against installed `tauri 2.13.1`:
  - `tauri::async_runtime::{Mutex, spawn_blocking, block_on}` is built into `tauri` (no direct `tokio` dependency needed for async mutex, blocking KDF/I/O offloading, or async unit tests).
  - `tauri::Emitter::emit` and `tauri::Manager::state` are built into `tauri`.
  - Background auto-lock ticker runs on a dedicated lightweight `std::thread` sleeping `Duration::from_secs(1)` (no `tokio::time` dependency required).
  - Constant-time password comparison uses a small pure-Rust helper with `std::hint::black_box` (no `subtle` crate required).

---

## 1. Error & IPC Serialization (`src-tauri/src/error.rs`)

### New `VaultError` Variants

Extend `VaultError` while preserving all `m0` variants and security invariants:

```rust
#[derive(Debug, Error)]
pub enum VaultError {
    // Existing m0 variants
    #[error("invalid vault format")]
    InvalidFormat,

    #[error("unsupported vault format version: {0}")]
    UnsupportedVersion(u8),

    #[error("cryptographic operation failed")]
    CryptoError,

    #[error("wrong master password or corrupted vault data")]
    WrongPasswordOrCorrupted,

    #[error("vault I/O error: {0}")]
    IoError(#[from] std::io::Error),

    #[error("vault serialization error")]
    SerializationError,

    #[error("vault already exists")]
    VaultAlreadyExists,

    #[error("vault not found")]
    VaultNotFound,

    // New m1 variants
    #[error("vault is locked")]
    VaultLocked,

    #[error("entry not found")]
    EntryNotFound,

    /// Security invariant: callers MUST only pass static/safe validation messages,
    /// never user passwords, keys, notes, or secret input values.
    #[error("invalid input: {0}")]
    InvalidInput(String),
}
```

### Structured IPC Error Serialization

Add `VaultError::error_code(&self) -> &'static str` and implement `serde::Serialize` directly on `VaultError`, emitting `{ "code": "<STABLE_CODE>", "message": "<safe display message>" }`:

| Variant | `code` |
| --- | --- |
| `InvalidFormat` | `"INVALID_FORMAT"` |
| `UnsupportedVersion(_)` | `"UNSUPPORTED_VERSION"` |
| `CryptoError` | `"CRYPTO_ERROR"` |
| `WrongPasswordOrCorrupted` | `"WRONG_PASSWORD_OR_CORRUPTED"` |
| `IoError(_)` | `"IO_ERROR"` |
| `SerializationError` | `"SERIALIZATION_ERROR"` |
| `VaultAlreadyExists` | `"VAULT_ALREADY_EXISTS"` |
| `VaultNotFound` | `"VAULT_NOT_FOUND"` |
| `VaultLocked` | `"VAULT_LOCKED"` |
| `EntryNotFound` | `"ENTRY_NOT_FOUND"` |
| `InvalidInput(_)` | `"INVALID_INPUT"` |

Implementing `Serialize` directly on `VaultError` lets all Tauri commands return `Result<T, VaultError>` with `?` while guaranteeing the frontend always receives a uniform `{ code, message }` JSON object that never leaks secrets.

---

## 2. Password Generator (`src-tauri/src/generator.rs`)

### Options & Bounds

```rust
pub const MIN_PASSWORD_LEN: usize = 8;
pub const MAX_PASSWORD_LEN: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasswordGenOptions {
    pub length: usize,
    pub uppercase: bool,
    pub lowercase: bool,
    pub digits: bool,
    pub symbols: bool,
    pub exclude_ambiguous: bool,
}
```

- `Default`: `length = 20`, `uppercase = true`, `lowercase = true`, `digits = true`, `symbols = true`, `exclude_ambiguous = false`.
- Character sets (ASCII byte slices):
  - `UPPERCASE`: `ABCDEFGHIJKLMNOPQRSTUVWXYZ`
  - `LOWERCASE`: `abcdefghijklmnopqrstuvwxyz`
  - `DIGITS`: `0123456789`
  - `SYMBOLS`: `!@#$%^&*()-_=+[]{}|;:,.<>?`
  - `AMBIGUOUS` (removed when `exclude_ambiguous == true`): `Il1O0|` (every category remains non-empty after filtering).

### Validation & Generation Algorithm

```rust
pub fn generate_password(options: &PasswordGenOptions) -> Result<Zeroizing<String>, VaultError>
```

1. Collect enabled character sets (applying `exclude_ambiguous` filter to each set).
2. Reject with `VaultError::InvalidInput(...)` if:
   - No character sets are enabled (`enabled_sets.is_empty()`).
   - `options.length < MIN_PASSWORD_LEN` or `options.length < enabled_sets.len()`.
   - `options.length > MAX_PASSWORD_LEN`.
3. **Unbiased CSPRNG index selection (`random_index(bound: usize) -> Result<usize, VaultError>`):**
   - Uses `crypto::fill_random::<4>()` (`rand::rngs::SysRng`) to draw a uniform `u32` (`val`).
   - Computes `total = 1u64 << 32` and `limit = total - (total % bound as u64)` (largest exact multiple of `bound` <= `2^32`).
   - Rejects and redraws whenever `val >= limit`, returning `(val % bound as u64) as usize` — eliminating modulo bias completely.
4. Allocate `buf = Zeroizing::new(Vec::with_capacity(options.length))`.
5. Sample 1 character from each enabled set so every enabled category is guaranteed present.
6. Sample the remaining `options.length - enabled_sets.len()` characters uniformly from the combined character pool.
7. Shuffle `buf` in-place via CSPRNG Fisher-Yates (`for i in (1..buf.len()).rev() { let j = random_index(i + 1)?; buf.swap(i, j); }`).
8. Move the backing `Vec<u8>` directly into `String::from_utf8(std::mem::take(&mut *buf))` wrapped in `Zeroizing::new(...)` so no extra copy of the secret string is allocated.

---

## 3. In-Memory Session State & Auto-Lock (`src-tauri/src/state.rs`)

### Constants, Events & DTOs

```rust
pub const DEFAULT_AUTO_LOCK_SECS: u64 = 300; // 5 minutes; 0 disables auto-lock
pub const VAULT_LOCKED_EVENT: &str = "vault-locked";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VaultLockedPayload {
    pub reason: &'static str, // "auto_lock" | "manual"
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VaultStatus {
    pub exists: bool,
    pub unlocked: bool,
    pub entry_count: usize,
    pub auto_lock_secs: u64,
}

/// Summary DTO returned by `list_entries` and `upsert_entry`.
/// Explicitly omits `password` and `notes`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EntrySummary {
    pub id: String,
    pub title: String,
    pub username: String,
    pub url: Option<String>,
    pub tags: Vec<String>,
    pub created_at: u64,
    pub updated_at: u64,
}

/// Full entry DTO returned only by `get_entry_secret(id)`.
/// Implements redacted `Debug` and manual `Zeroize` + `Drop` + `ZeroizeOnDrop`.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct EntryDetail {
    pub id: String,
    pub title: String,
    pub username: String,
    pub password: String,
    pub url: Option<String>,
    pub notes: Option<String>,
    pub tags: Vec<String>,
    pub created_at: u64,
    pub updated_at: u64,
}

/// Input DTO for `upsert_entry`.
/// Implements redacted `Debug` and manual `Zeroize` + `Drop` + `ZeroizeOnDrop`.
#[derive(Clone, Deserialize)]
pub struct UpsertEntryInput {
    pub id: Option<String>,
    pub title: String,
    pub username: String,
    pub password: String,
    pub url: Option<String>,
    pub notes: Option<String>,
    pub tags: Vec<String>,
}
```

### Session Struct & Zeroization

```rust
struct UnlockedSession {
    vault: Vault,                       // Zeroize + ZeroizeOnDrop (from m0)
    master_password: Zeroizing<Vec<u8>>, // Zeroized immediately on drop
}
```

Dropping `UnlockedSession` (e.g., via `inner.session.take()`) immediately zeroizes both the entire decrypted `Vault` and the cached `master_password`.

### Concurrency, Blocking Work & Consistency Architecture

```rust
pub struct AppState {
    /// Serializes KDF/disk operations (`init_vault`, `unlock_vault`, `upsert_entry`,
    /// `delete_entry`, `change_master_password`) so concurrent writes cannot race on
    /// disk or clobber each other, without blocking fast in-memory operations or lock.
    io_lock: tauri::async_runtime::Mutex<()>,

    /// Short-held mutex protecting session state, `last_activity`, `auto_lock_secs`,
    /// and `session_gen`. NEVER held across `.await`, Argon2id KDF, or filesystem I/O.
    inner: std::sync::Mutex<SessionInner>,
}

struct SessionInner {
    vault_path: PathBuf,
    session: Option<UnlockedSession>,
    /// Incremented on every init/unlock/lock transition to prevent a slow in-flight
    /// save from committing into or resurrecting a session locked while I/O was running.
    session_gen: u64,
    last_activity: Option<Instant>,
    auto_lock_secs: u64,
}
```

**Why this two-lock + `session_gen` design works cleanly:**

1. **No main-thread or mutex blocking during Argon2id / disk I/O:**
   - All KDF/disk methods (`init_vault`, `unlock_vault`, `upsert_entry`, `delete_entry`, `change_master_password`) are `async` and offload Argon2id + disk I/O onto `tauri::async_runtime::spawn_blocking`.
   - `inner` is only locked for microseconds before and after `spawn_blocking`, so `vault_status`, `lock_vault`, `touch_activity`, `list_entries`, `get_entry_secret`, and the auto-lock watcher never stall behind a 64 MiB Argon2id derivation.
2. **No concurrent write races:**
   - `io_lock.lock().await` serializes disk-touching operations so two overlapping `upsert_entry` / `delete_entry` / `change_master_password` calls execute strictly in order.
3. **Strict disk-first consistency invariant:**
   - Mutating operations clone a **candidate** `Vault` (and candidate `master_password` if changing passwords), apply the mutation to the candidate, and call `vault::save_vault` inside `spawn_blocking`.
   - If `save_vault` fails for any reason, `inner.session` is untouched (RAM remains identical to disk) and the candidate copies are zeroized on drop.
   - Only after `save_vault` (or `load_vault` in `unlock_vault` / `create_vault` in `init_vault`) returns `Ok(...)` does the operation re-acquire `inner` and verify `inner.session_gen == expected_gen` (and `inner.session.is_some()` for mutations) before committing into `inner.session` and refreshing `last_activity`.
   - `AppState::lock()` **always** increments `session_gen` (even if no session is currently unlocked), so a manual lock cleanly cancels any in-flight `unlock_vault`, `init_vault`, or disk save (`Err(VaultError::VaultLocked)`), guaranteeing RAM stays securely locked and zeroized.
4. **Constant-time password verification for `change_master_password`:**
   - Verified using a pure-Rust `constant_time_eq(a: &[u8], b: &[u8]) -> bool` helper that XOR-accumulates length difference and byte differences across `0..a.len().max(b.len())` with `std::hint::black_box`, avoiding timing short-circuits without adding any crates.

### Auto-Lock Logic & Background Watcher

- `AppState::lock_if_expired(&self, now: Instant) -> bool`:
  - Locks `inner`; returns `false` if `session.is_none()` or `auto_lock_secs == 0`.
  - Checks `last_activity`: if `now.saturating_duration_since(last) >= Duration::from_secs(auto_lock_secs)`, drops `session` (zeroizing RAM), increments `session_gen`, sets `last_activity = None`, and returns `true`.
- `pub fn spawn_auto_lock_watcher(app_handle: tauri::AppHandle)`:
  - Started in `tauri::Builder::setup(...)`.
  - Spawns a named background OS thread (`"noxis-auto-lock"`) that sleeps `Duration::from_secs(1)` in a loop, calls `app_handle.state::<AppState>().lock_if_expired(Instant::now())`, and when `true`, emits `VAULT_LOCKED_EVENT` (`"vault-locked"`) with `VaultLockedPayload { reason: "auto_lock" }`.

### `AppState` Public Methods

- `pub fn new(vault_path: PathBuf) -> Self`
- `pub fn with_default_path() -> Result<Self, VaultError>`
- `pub fn status(&self) -> VaultStatus`
- `pub async fn init_vault(&self, master_password: Zeroizing<String>) -> Result<VaultStatus, VaultError>`
- `pub async fn unlock_vault(&self, master_password: Zeroizing<String>) -> Result<VaultStatus, VaultError>`
- `pub fn lock(&self) -> bool` (returns whether an unlocked session was active)
- `pub fn lock_if_expired(&self, now: Instant) -> bool`
- `pub fn touch_activity(&self)` (updates `last_activity = Some(Instant::now())` if unlocked)
- `pub fn set_auto_lock_timeout(&self, seconds: u64)` (updates `auto_lock_secs`, refreshes `last_activity` if unlocked)
- `pub fn list_entries(&self) -> Result<Vec<EntrySummary>, VaultError>` (requires unlocked, refreshes `last_activity`)
- `pub fn get_entry_secret(&self, id: &str) -> Result<EntryDetail, VaultError>` (requires unlocked, refreshes `last_activity`)
- `pub async fn upsert_entry(&self, input: UpsertEntryInput) -> Result<EntrySummary, VaultError>` (requires unlocked, refreshes `last_activity`, rejects `input.title.trim().is_empty()`, preserves `created_at` on update, bumps `vault.updated_at`, disk-first)
- `pub async fn delete_entry(&self, id: String) -> Result<(), VaultError>` (requires unlocked, refreshes `last_activity`, bumps `vault.updated_at`, disk-first)
- `pub async fn change_master_password(&self, current_password: Zeroizing<String>, new_password: Zeroizing<String>) -> Result<(), VaultError>` (requires unlocked, refreshes `last_activity`, constant-time check of `current_password`, rejects empty `new_password`, disk-first)

---

## 4. Tauri IPC Commands (`src-tauri/src/commands.rs`)

All incoming password `String` arguments are immediately wrapped in `Zeroizing::new(...)` on entry so transient buffers are zeroized on drop. Every authenticated command refreshes `last_activity`.

| Command | Exact Signature | Behavior |
| --- | --- | --- |
| `vault_status` | `pub fn vault_status(state: State<'_, AppState>) -> VaultStatus` | Returns `{ exists, unlocked, entry_count, auto_lock_secs }`. |
| `init_vault` | `pub async fn init_vault(master_password: String, state: State<'_, AppState>) -> Result<VaultStatus, VaultError>` | Wraps password in `Zeroizing`, rejects empty password (`InvalidInput`), creates vault on disk via `spawn_blocking`, unlocks session, returns status. |
| `unlock_vault` | `pub async fn unlock_vault(master_password: String, state: State<'_, AppState>) -> Result<VaultStatus, VaultError>` | Wraps password in `Zeroizing`, decrypts vault from disk via `spawn_blocking`, installs RAM session, returns status. |
| `lock_vault` | `pub fn lock_vault(app: AppHandle, state: State<'_, AppState>)` | Immediately zeroizes RAM session (`state.lock()`) and emits `"vault-locked"` with `{ reason: "manual" }` only when `state.lock()` returns `true` (an unlocked session was active). |
| `touch_activity` | `pub fn touch_activity(state: State<'_, AppState>)` | Refreshes `last_activity` when unlocked. |
| `set_auto_lock_timeout` | `pub fn set_auto_lock_timeout(seconds: u64, state: State<'_, AppState>)` | Sets `auto_lock_secs` (`0` disables auto-lock) and refreshes `last_activity` if unlocked. |
| `list_entries` | `pub fn list_entries(state: State<'_, AppState>) -> Result<Vec<EntrySummary>, VaultError>` | Requires unlocked session; returns summaries with **no** `password` or `notes`. |
| `get_entry_secret` | `pub fn get_entry_secret(id: String, state: State<'_, AppState>) -> Result<EntryDetail, VaultError>` | Requires unlocked session; returns full `EntryDetail` for `id` (or `EntryNotFound`). |
| `upsert_entry` | `pub async fn upsert_entry(input: UpsertEntryInput, state: State<'_, AppState>) -> Result<EntrySummary, VaultError>` | Creates (`id: None`) or updates (`id: Some(id)`, preserving `created_at`), persists atomically disk-first, returns updated `EntrySummary`. |
| `delete_entry` | `pub async fn delete_entry(id: String, state: State<'_, AppState>) -> Result<(), VaultError>` | Removes entry `id` (or `EntryNotFound`), persists atomically disk-first. |
| `change_master_password` | `pub async fn change_master_password(current_password: String, new_password: String, state: State<'_, AppState>) -> Result<(), VaultError>` | Wraps both passwords in `Zeroizing`, verifies `current_password` in constant time, rejects empty `new_password`, re-encrypts & saves atomically disk-first, updates session password. |
| `generate_password` | `pub fn generate_password(options: Option<PasswordGenOptions>) -> Result<String, VaultError>` | Uses `options.unwrap_or_default()`, calls `generator::generate_password`, moves `String` out of `Zeroizing` at the IPC boundary. |

---

## 5. `src-tauri/src/lib.rs` Integration

- Remove the `greet` scaffold command.
- Register modules:
  ```rust
  pub mod commands;
  pub mod crypto;
  pub mod error;
  pub mod generator;
  pub mod state;
  pub mod vault;
  ```
- In `pub fn run()`:
  - Construct `AppState::with_default_path().expect("failed to resolve default vault path")`.
  - Register `.manage(app_state)`.
  - In `.setup(|app| { state::spawn_auto_lock_watcher(app.handle().clone()); Ok(()) })`, start the background auto-lock watcher.
  - Register all 12 commands in `.invoke_handler(tauri::generate_handler![...])`.

---

## 6. Test Plan

Verify with:
- `cargo test --manifest-path src-tauri/Cargo.toml`
- `cargo check --manifest-path src-tauri/Cargo.toml` (confirming zero warnings including full Tauri command macro expansion)

### `error.rs` Unit Tests
1. **`vault_error_serializes_structured_code_and_message`**: Verifies `serde_json::to_value(err)` yields `{ "code": "...", "message": "..." }` across variants and never includes secret payloads.

### `generator.rs` Unit Tests
2. **`default_options_generate_strong_unique_passwords`**: Verifies default length (20), presence of uppercase/lowercase/digits/symbols, and uniqueness across consecutive calls.
3. **`charset_subset_and_exclude_ambiguous`**: Verifies individual subsets (e.g., digits-only, uppercase+lowercase) produce only allowed characters and `exclude_ambiguous = true` never emits any character from `Il1O0|`.
4. **`invalid_options_rejected`**: Rejects all-false charsets, length `< 8`, and length `> 128` with `VaultError::InvalidInput(_)`.

### `state.rs` Unit Tests (using `tauri::async_runtime::block_on` and isolated temp directories)
5. **`full_session_lifecycle_and_secret_isolation`**:
   - Initial `status()` reports `exists = false, unlocked = false, entry_count = 0`.
   - `init_vault` rejects empty password (`InvalidInput`), succeeds with valid password, unlocks session.
   - `lock` -> `list_entries` and `get_entry_secret` fail with `VaultLocked`.
   - `unlock_vault` with wrong password fails (`WrongPasswordOrCorrupted`); right password succeeds.
   - `upsert_entry` (create) returns `EntrySummary` (verify serialized JSON of `EntrySummary` contains **no** `"password"` or `"notes"` keys).
   - `list_entries` returns summary without secrets; `get_entry_secret` returns full `EntryDetail` with exact password & notes.
   - `upsert_entry` (update existing `id`) updates fields and `updated_at` while strictly preserving `created_at`; unknown `id` fails with `EntryNotFound`.
   - `delete_entry` removes entry and persists to disk; deleting missing `id` fails with `EntryNotFound`.
   - `lock` clears RAM session so subsequent operations return `VaultLocked`, and re-unlocking from disk reflects all persisted changes.
6. **`change_master_password_verifies_and_persists`**:
   - Wrong current password rejected with `WrongPasswordOrCorrupted` (disk & session unchanged).
   - Empty new password rejected with `InvalidInput`.
   - Valid change persists to disk; after `lock`, old password fails (`WrongPasswordOrCorrupted`) and new password unlocks with all entries intact.
7. **`disk_first_consistency_on_save_failure`**:
   - Replaces the vault path with a directory (or unwritable target) after unlocking, calls `upsert_entry`, `delete_entry`, and `change_master_password`; verifies all return `Err(VaultError::IoError(_))` and the in-memory `Vault` + `master_password` remain completely unchanged.
8. **`auto_lock_expiration_and_activity_refresh`**:
   - Unlocks session, sets timeout to `60s`, verifies `lock_if_expired(now + 59s) == false`, verifies `lock_if_expired(now + 60s) == true` and session is locked (`VaultLocked`).
   - Re-unlocks, verifies `set_auto_lock_timeout(0)` disables auto-lock (`lock_if_expired(now + 10_000s) == false`).
   - Verifies `touch_activity()` resets the idle clock cleanly without any thread sleeps.
9. **All existing `m0` tests (`crypto::tests::*`, `vault::tests::*`) continue passing unchanged.**
