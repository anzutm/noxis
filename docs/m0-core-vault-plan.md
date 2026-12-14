# Stage 1 (m0): Core Vault & Crypto Engine — Implementation Plan

## Scope & Boundaries

This plan covers **Stage 1 (`m0`)** of Noxis: the core Rust cryptographic engine, vault data model, and atomic Linux disk persistence under `src-tauri/src/`.

- **In scope (`m0`):** `src-tauri/src/error.rs`, `src-tauri/src/crypto.rs`, `src-tauri/src/vault.rs`, module registration in `src-tauri/src/lib.rs`, and comprehensive unit tests run via `cargo test --manifest-path src-tauri/Cargo.toml`.
- **Out of scope (`m1+`):** Tauri IPC commands, in-memory unlocked session state, auto-lock timers, clipboard handling, system tray, frontend files (`src/`, `index.html`, `package.json`), and `tauri.conf.json`.
- **Dependencies:** Zero changes to `src-tauri/Cargo.toml` or `src-tauri/Cargo.lock` are required.

---

## 1. Dependency & API Verification

Verified against `src-tauri/Cargo.toml` (Rust edition `2024`), `src-tauri/Cargo.lock`, and resolved Cargo metadata:

| Crate | Exact Version | Enabled Features | API & Compatibility Notes |
| --- | --- | --- | --- |
| `argon2` | `0.6.0` | `alloc`, `default`, `getrandom`, `password-hash` | `Params::new(65_536, 3, 1, Some(32))` is a `const fn -> Result<Params, argon2::Error>`. `Argon2::new(Algorithm::Argon2id, Version::V0x13, params).hash_password_into(pwd, salt, out)` writes raw 32-byte key material directly into `&mut [u8]`. |
| `aes-gcm` | `0.11.1` | `aes`, `alloc`, `default`, `getrandom` | Uses `aead 0.6.1`, `crypto-common 0.2.2`, and `hybrid-array 0.4.16` (replaces `generic-array` from `0.10.x`). Initialize via `Aes256Gcm::new_from_slice(&*key)` (`aes_gcm::KeyInit`). Nonces are `aes_gcm::aead::Nonce<Aes256Gcm>` (`hybrid_array::Array<u8, U12>`), constructed via `Nonce::from([u8; 12])` (not the removed `Nonce::from_slice`). AAD encryption/decryption uses `aes_gcm::aead::{Aead, Payload}` (`Payload { msg, aad }`). Note: `aes-gcm`'s optional `zeroize` feature is not enabled in `Cargo.toml`, so internal AES round-key schedules are not wiped by `aes-gcm` itself; our derived key (`Zeroizing<[u8; 32]>`) and decrypted plaintext (`Zeroizing<Vec<u8>>`) are zeroized on drop. |
| `rand` | `0.10.5` | `alloc`, `default`, `std`, `std_rng`, `sys_rng`, `thread_rng` | Depends on `rand_core 0.10.1` and `getrandom 0.4.4`. Breaking change vs `0.8`/`0.9`: `OsRng` is replaced by `rand::rngs::SysRng` (re-exported from `getrandom`), which implements `rand::TryRng` and `rand::TryCryptoRng`. Calling `SysRng.try_fill_bytes(&mut buf)` queries the OS CSPRNG (`getrandom(2)` on Linux) directly and lets us map any OS entropy error cleanly to `VaultError::CryptoError` without panicking. |
| `zeroize` | `1.9.2` | `alloc`, `default` | **`derive` / `zeroize_derive` is NOT enabled** in `Cargo.toml`, so `#[derive(Zeroize, ZeroizeOnDrop)]` is unavailable without adding crate features. `Zeroizing<T>` and `Zeroize` impls for `u32`, `u64`, `[u8; N]`, `Vec<Z>`, `String`, and `Option<Z>` are all available via `alloc`. We will implement `Zeroize`, `Drop` (calling `self.zeroize()`), and the marker trait `ZeroizeOnDrop` **manually** on `VaultEntry` and `Vault`, keeping `Cargo.toml` untouched. |
| `thiserror` | `2.0.21` | `default`, `std` | Full `#[derive(Debug, thiserror::Error)]`, `#[error(...)]`, and `#[from]` support. |
| `serde` | `1.0.230` | `alloc`, `default`, `derive`, `rc`, `serde_derive`, `std` | Full `#[derive(Serialize, Deserialize)]` support. |
| `serde_json` | `1.0.157` | `alloc`, `default`, `raw_value`, `std`, `unbounded_depth` | `serde_json::to_vec` / `serde_json::from_slice` for vault JSON encoding/decoding. |
| Rust Edition | `2024` | — | `std::env::set_var` / `remove_var` are `unsafe` in Rust 2024. Path resolution logic will be split into a pure helper `resolve_vault_path(Option<&OsStr>, Option<&OsStr>)` so unit tests stay 100% safe and race-free without mutating process environment variables. |

---

## 2. Module Architecture & Exact Signatures

### 2.1 `src-tauri/src/error.rs`

Defines `VaultError` with `thiserror::Error`. Neither `Display` nor `Debug` will ever include master passwords, derived keys, decrypted plaintext, or raw `serde_json` error payloads (since `serde_json::Error` can embed unexpected string fragments from JSON payloads on type mismatch).

```rust
use thiserror::Error;

#[derive(Debug, Error)]
pub enum VaultError {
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
}

impl From<serde_json::Error> for VaultError {
    fn from(_err: serde_json::Error) -> Self {
        Self::SerializationError
    }
}
```

### 2.2 `src-tauri/src/crypto.rs`

Implements Argon2id key derivation and AES-256-GCM authenticated encryption over Binary Vault Format v1.

**Binary Vault Format v1 Layout:**

```text
+---------------+-------------------+---------------+---------------+------------------------+
| Magic (4 B)   | Version (1 B)     | Salt (16 B)   | Nonce (12 B)  | Ciphertext + Tag       |
| b"NOXS"       | 0x01              | CSPRNG bytes  | CSPRNG bytes  | (>= 16 B GCM auth tag) |
+---------------+-------------------+---------------+---------------+------------------------+
|<--------- 5-byte AAD ------------>|
|<--------------------- Minimum total length: 49 bytes (5+16+12+16) ------------------------>|
```

**Constants & Exact Signatures:**

```rust
use zeroize::Zeroizing;
use crate::error::VaultError;

pub const VAULT_MAGIC: &[u8; 4] = b"NOXS";
pub const VAULT_FORMAT_VERSION: u8 = 0x01;
pub const HEADER_LEN: usize = 5; // 4-byte magic + 1-byte version
pub const SALT_LEN: usize = 16;
pub const NONCE_LEN: usize = 12;
pub const GCM_TAG_LEN: usize = 16;
pub const MIN_VAULT_LEN: usize = HEADER_LEN + SALT_LEN + NONCE_LEN + GCM_TAG_LEN; // 49 bytes

pub const ARGON2_M_COST_KIB: u32 = 65_536; // 64 MiB
pub const ARGON2_T_COST: u32 = 3;
pub const ARGON2_P_COST: u32 = 1;
pub const KEY_LEN: usize = 32;

/// Derive a 256-bit key using Argon2id v0x13 (m=65536 KiB, t=3, p=1).
fn derive_key(
    master_password: &[u8],
    salt: &[u8; SALT_LEN],
) -> Result<Zeroizing<[u8; KEY_LEN]>, VaultError>;

/// Fill a fixed-size byte array from the OS CSPRNG (`rand::rngs::SysRng`).
fn fill_random<const N: usize>() -> Result<[u8; N], VaultError>;

/// Encrypt plaintext with Argon2id + AES-256-GCM, binding `[magic || version]` as AAD.
pub fn encrypt(plaintext: &[u8], master_password: &[u8]) -> Result<Vec<u8>, VaultError>;

/// Validate header, derive key, verify AAD + GCM tag, and return zeroizing plaintext.
pub fn decrypt(data: &[u8], master_password: &[u8]) -> Result<Zeroizing<Vec<u8>>, VaultError>;
```

**Implementation Flow:**

- `encrypt`:
  1. Generate fresh 16-byte `salt` and 12-byte `nonce_bytes` via `SysRng.try_fill_bytes`.
  2. Derive `key: Zeroizing<[u8; 32]>` via `derive_key(master_password, &salt)?`.
  3. Construct 5-byte `header = [b'N', b'O', b'X', b'S', VAULT_FORMAT_VERSION]`.
  4. Initialize `Aes256Gcm::new_from_slice(key.as_ref())` and encrypt with `Payload { msg: plaintext, aad: &header }` using `Nonce::from(nonce_bytes)`.
  5. Allocate output `Vec::with_capacity(HEADER_LEN + SALT_LEN + NONCE_LEN + ciphertext.len())` and concatenate `header`, `salt`, `nonce_bytes`, and `ciphertext`.
- `decrypt`:
  1. If `data.len() < HEADER_LEN`, return `Err(VaultError::InvalidFormat)`.
  2. If `&data[..4] != VAULT_MAGIC`, return `Err(VaultError::InvalidFormat)`.
  3. Read `version = data[4]`. If `version != VAULT_FORMAT_VERSION`, return `Err(VaultError::UnsupportedVersion(version))`.
  4. If `data.len() < MIN_VAULT_LEN`, return `Err(VaultError::InvalidFormat)` (prevents truncated salt/nonce/tag).
  5. Extract `header = &data[0..5]`, `salt: [u8; 16] = data[5..21]`, `nonce_bytes: [u8; 12] = data[21..33]`, and `ciphertext = &data[33..]`.
  6. Derive `key = derive_key(master_password, &salt)?`.
  7. Decrypt using `Aes256Gcm::new_from_slice(key.as_ref())` and `Payload { msg: ciphertext, aad: header }`, mapping any AEAD error to `VaultError::WrongPasswordOrCorrupted`.
  8. Wrap resulting `Vec<u8>` in `Zeroizing::new(plaintext)` and return `Ok(...)`.

### 2.3 `src-tauri/src/vault.rs`

Defines the vault schema, zeroization semantics, redacted `Debug` output, and atomic Linux disk I/O.

**Data Structures & Signatures:**

```rust
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, ZeroizeOnDrop};
use crate::error::VaultError;

pub const VAULT_SCHEMA_VERSION: u32 = 1;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultEntry {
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

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Vault {
    pub version: u32,
    pub created_at: u64,
    pub updated_at: u64,
    pub entries: Vec<VaultEntry>,
}
```

**Trait & Helper Implementations:**

- **Custom `fmt::Debug` on `VaultEntry` and `Vault`:** Redacts `password` (`"[REDACTED]"`) and `notes` (`Some("[REDACTED]")` / `None`) so secrets cannot leak through debug formatting or test failure logs.
- **Manual `Zeroize` + `Drop` + `ZeroizeOnDrop`:**
  - `VaultEntry::zeroize(&mut self)` calls `.zeroize()` on `id`, `title`, `username`, `password`, `url`, `notes`, `tags`, `created_at`, and `updated_at`.
  - `impl Drop for VaultEntry` invokes `self.zeroize()`; `impl ZeroizeOnDrop for VaultEntry {}`.
  - `Vault::zeroize(&mut self)` calls `.zeroize()` on `version`, `created_at`, `updated_at`, and `entries` (`Vec<VaultEntry>::zeroize` wipes spare capacity, zeroizes every element, and clears the vector).
  - `impl Drop for Vault` invokes `self.zeroize()`; `impl ZeroizeOnDrop for Vault {}`.
- **Constructors & Utilities:**
  - `pub fn current_unix_timestamp() -> u64` — seconds since `SystemTime::UNIX_EPOCH` (`unwrap_or_default()`).
  - `pub fn generate_entry_id() -> Result<String, VaultError>` — 16 CSPRNG bytes from `SysRng` encoded as a 32-character lowercase hex string.
  - `impl Vault { pub fn new() -> Self }` — initializes empty vault with `VAULT_SCHEMA_VERSION` and current Unix timestamp.
  - `impl VaultEntry { pub fn new(title: String, username: String, password: String, url: Option<String>, notes: Option<String>, tags: Vec<String>) -> Result<Self, VaultError> }` — generates CSPRNG hex `id` and current timestamps.
- **Disk Persistence & Paths:**
  - `pub fn default_vault_path() -> Result<PathBuf, VaultError>` — reads `XDG_DATA_HOME` and `HOME` and delegates to internal `resolve_vault_path(xdg_data_home: Option<&OsStr>, home: Option<&OsStr>) -> Result<PathBuf, VaultError>`:
    - If `XDG_DATA_HOME` is set and non-empty: `<XDG_DATA_HOME>/noxis/vault.enc`.
    - Else if `HOME` is set and non-empty: `<HOME>/.local/share/noxis/vault.enc`.
    - Else: `Err(VaultError::IoError(io::Error::new(ErrorKind::NotFound, ...)))`.
  - `pub fn save_vault(path: &Path, vault: &Vault, master_password: &[u8]) -> Result<(), VaultError>`:
    1. Validate `path` has a file name and parent directory (fallback to `"."` if parent is empty).
    2. Serialize `vault` into `Zeroizing::new(serde_json::to_vec(vault)?)` so intermediate plaintext JSON is zeroized on drop.
    3. Encrypt with `crypto::encrypt(&plaintext, master_password)?`.
    4. Check whether `parent` already exists (`let parent_existed = parent.exists()`). If not, create `parent` via `DirBuilder::new().recursive(true).mode(0o700).create(parent)` (Unix) / `fs::create_dir_all(parent)` (non-Unix) and explicitly enforce `0o700` permissions on the newly created `parent` via `fs::set_permissions(parent, Permissions::from_mode(0o700))`. Never mutate permissions of a pre-existing parent directory (such as `/tmp` or `.`).
    5. Generate a unique same-directory temp filename using CSPRNG bytes: `.<file_name>.<16-hex-chars>.tmp`.
    6. Open temp file with `OpenOptions::new().write(true).create_new(true).mode(0o600)` (via `std::os::unix::fs::OpenOptionsExt` on Unix) so it is created atomically with `0o600` (`O_CREAT | O_EXCL`), blocking symlink replacement and eliminating any permissive window. Explicitly call `file.set_permissions(Permissions::from_mode(0o600))` on Unix.
    7. Write all encrypted bytes (`write_all`), call `file.sync_all()`, close the file handle, and atomically replace target with `fs::rename(&tmp_path, path)`.
    8. Best-effort `fsync` on the parent directory handle to persist the rename entry.
    9. **Failure cleanup:** If any step after temp file creation fails (write, permission set, `sync_all`, or `rename`), immediately remove `tmp_path` (`let _ = fs::remove_file(&tmp_path)`) before returning the error.
  - `pub fn load_vault(path: &Path, master_password: &[u8]) -> Result<Vault, VaultError>`:
    1. Read file bytes via `fs::read(path)`, mapping `io::ErrorKind::NotFound` to `VaultError::VaultNotFound` and all other errors to `VaultError::IoError`.
    2. Decrypt bytes via `crypto::decrypt(&data, master_password)?` into `Zeroizing<Vec<u8>>`.
    3. Deserialize JSON via `serde_json::from_slice(&plaintext)?` (returning `VaultError::SerializationError` on failure; `plaintext` is automatically zeroized on drop).
    4. Return `Ok(vault)`.
  - `pub fn create_vault(path: &Path, master_password: &[u8]) -> Result<Vault, VaultError>`:
    1. Reject if `path.exists()` with `Err(VaultError::VaultAlreadyExists)`.
    2. Create `Vault::new()`, persist via `save_vault(path, &vault, master_password)?`, and return `Ok(vault)`.

### 2.4 `src-tauri/src/lib.rs`

Register the new modules at the top of `src-tauri/src/lib.rs` while leaving the existing `greet` command and `run()` Tauri builder scaffold untouched:

```rust
pub mod crypto;
pub mod error;
pub mod vault;
```

---

## 3. Edge Cases & Security Invariants

1. **Header AAD Binding:** The 5-byte header (`b"NOXS"` + `0x01`) is passed as AES-256-GCM AAD during encryption and decryption. Any mutation to the magic bytes or version byte fails either format validation (pre-KDF) or GCM tag verification (if a future/compatible version byte were forged).
2. **Fresh Salt & Nonce Per Write:** Every `encrypt()` call (and therefore every `save_vault()`) generates a brand-new 16-byte salt and 12-byte nonce from `SysRng`, preventing AES-GCM nonce reuse even across repeated saves under the same master password.
3. **Header Validation Ordering:** `decrypt()` validates `len >= 5`, `magic == b"NOXS"`, and `version == 0x01` *before* checking `len >= 49` and *before* running Argon2id. Invalid headers or unsupported versions fail fast without wasting 64 MiB / CPU on KDF, and a short input with `NOXS\x02` accurately reports `UnsupportedVersion(2)`.
4. **Empty Plaintext & Empty Password Handling:** Encrypting `&[]` produces a valid 49-byte ciphertext (header + salt + nonce + 16-byte tag) and decrypts back to `&[]`. Argon2id accepts arbitrary byte slices (including empty or arbitrary UTF-8/binary passwords).
5. **Memory Zeroization:** Derived 32-byte keys (`Zeroizing<[u8; 32]>`), serialized vault JSON buffers (`Zeroizing<Vec<u8>>`), decrypted plaintext buffers (`Zeroizing<Vec<u8>>`), `VaultEntry`, and `Vault` are all explicitly zeroized on drop.
6. **Zero Secret Leakage in Errors & Debug:** `VaultError` never embeds passwords, keys, or raw `serde_json::Error` payloads; `VaultEntry` redacts `password` and `notes` in `Debug`.
7. **Atomic Persistence & Strict Unix Permissions:**
   - Newly created parent directory enforced at `0o700`; pre-existing parent directories (e.g., `/tmp`, `.`) keep their original permissions unchanged.
   - Temp file created in the *same directory* (guaranteeing same filesystem for atomic `rename(2)`) with `create_new(true)` (`O_EXCL`) and `0o600` mode from creation.
   - `sync_all()` flushes ciphertext to disk before `rename` replaces the target vault file.
   - Cleanup guard guarantees zero leftover `.tmp` files on both success and failure paths (e.g., if `rename` fails because target is a directory).

---

## 4. Test Plan

All tests will run via:

```bash
cargo test --manifest-path src-tauri/Cargo.toml
```

### `crypto.rs` Unit Tests
1. **`encrypt_decrypt_roundtrip`**: Encrypts representative plaintext (and empty plaintext `&[]`), confirms output starts with `b"NOXS\x01"`, confirms ciphertext differs from plaintext and two encryptions of the same plaintext produce different salts/nonces/ciphertexts, and verifies `decrypt` returns exact original bytes.
2. **`wrong_master_password_fails`**: Encrypts with password A, decrypts with password B, asserts `Err(VaultError::WrongPasswordOrCorrupted)`.
3. **`tampering_header_salt_nonce_ciphertext_or_tag_fails`**:
   - Flip bit in magic bytes -> `Err(VaultError::InvalidFormat)`.
   - Flip bit in version byte -> `Err(VaultError::UnsupportedVersion(_))`.
   - Flip bit in salt (bytes `5..21`) -> `Err(VaultError::WrongPasswordOrCorrupted)`.
   - Flip bit in nonce (bytes `21..33`) -> `Err(VaultError::WrongPasswordOrCorrupted)`.
   - Flip bit in ciphertext body -> `Err(VaultError::WrongPasswordOrCorrupted)`.
   - Flip bit in trailing GCM auth tag -> `Err(VaultError::WrongPasswordOrCorrupted)`.
   - Also directly test AAD enforcement by constructing a valid v1 payload encrypted under different AAD (or verifying header-authenticated decryption rejects mismatched AAD).
4. **`invalid_magic_unsupported_version_and_truncated_input`**:
   - Empty slice, `< 5` bytes, wrong magic `b"XXXX\x01..."`, valid header but `< 49` bytes -> `Err(VaultError::InvalidFormat)`.
   - Valid magic with version `0x02` or `0x00` -> `Err(VaultError::UnsupportedVersion(v))`.

### `vault.rs` Unit Tests
5. **`save_and_load_vault_roundtrip_permissions_and_no_tmp`**:
   - Uses a unique directory under `std::env::temp_dir()` (cleaned up after the test).
   - Creates a `Vault` with multiple `VaultEntry` items exercising all fields (`id`, `title`, `username`, `password`, `url: Some/None`, `notes: Some/None`, `tags`, `created_at`, `updated_at`).
   - Calls `save_vault` into a non-existent subdirectory, verifies the vault file exists with exact Unix mode `0o600` (`mode & 0o777 == 0o600`), verifies the newly created parent dir has `0o700`, and verifies zero `.tmp` files remain in the directory.
   - Also verifies saving into a pre-existing directory (e.g., `0o755`) does **not** alter that pre-existing directory's permissions.
   - Calls `load_vault` with the right password and asserts exact equality of all vault and entry fields.
   - Calls `load_vault` with a wrong password and asserts `Err(VaultError::WrongPasswordOrCorrupted)`.
   - Calls `save_vault` a second time (overwrite existing vault) and verifies updated content loads cleanly with `0o600` and no leftover `.tmp`.
6. **`load_missing_vault_and_create_existing_vault`**:
   - `load_vault` on non-existent path returns `Err(VaultError::VaultNotFound)`.
   - `create_vault` on an existing path returns `Err(VaultError::VaultAlreadyExists)`.
7. **`save_vault_cleans_up_tmp_on_rename_failure`**:
   - Point `save_vault` at a path that is an existing directory so `fs::rename` fails; assert `Err(VaultError::IoError(_))` and assert zero `.tmp` files are left behind in the parent directory.
8. **`default_vault_path_resolution`**:
   - Tests `resolve_vault_path` with `XDG_DATA_HOME` set, `XDG_DATA_HOME` empty/unset with `HOME` set, and both unset.
9. **`zeroize_and_redacted_debug`**:
   - Verifies calling `entry.zeroize()` / `vault.zeroize()` clears sensitive fields (`password`, `notes`, `entries`, etc.) and verifies `format!("{:?}", entry)` does not contain the plaintext password or notes.
