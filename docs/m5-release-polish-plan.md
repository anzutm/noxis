# Stage 6 (m5): Persistent Config, Custom App Icon, Vault Info & Linux Release Packaging — Implementation Plan

## Scope & Boundaries

This plan covers **Stage 6 (`m5`)** of Noxis: persistent non-sensitive user preferences (`config.json`), read-only Vault storage info in Settings, a custom minimalist geometric Noxis app & tray icon, Linux `.desktop` + Arch/CachyOS `PKGBUILD` packaging, repository documentation (`README.md`, `LICENSE`), and release binary verification.

- **In scope (`m5`):**
  - `src-tauri/src/config.rs` (new): `AppConfig`, XDG path resolution, atomic `0600` persistence, graceful fallback on missing/corrupt JSON, unit tests.
  - `src-tauri/src/{lib.rs,state.rs,clipboard.rs,commands.rs}`: load `AppConfig` at startup, persist on `set_auto_lock_timeout` / `set_clipboard_clear_timeout` / `set_close_to_tray`, expose `vault_path: String` in `VaultStatus`.
  - `src/types.ts`, `src/ui/views/workspace.ts`, `src/ui/views/settings.ts`, `src/styles.css`: read-only **Vault** info section (`Format` + `Location` with 1-click Copy using `sensitive: false`).
  - `packaging/linux/noxis.svg`: custom geometric Noxis icon SVG + regenerated Tauri bundle icons in `src-tauri/icons/`.
  - `packaging/linux/noxis.desktop`, `packaging/linux/PKGBUILD`.
  - `src-tauri/Cargo.toml`: verify `[profile.release]` (`opt-level = 3`, `lto = true`, `codegen-units = 1`, `panic = "abort"`, `strip = true` — already present) and polish `[package]` metadata (`description`, `license`).
  - `README.md` (replace Tauri template) and `LICENSE` (MIT, 2026).
- **Out of scope:** Storing any secrets in `config.json` or `localStorage`, adding new npm or Cargo dependencies, or weakening any `m0`–`m4` cryptographic, zeroization, clipboard, tray, or XSS invariant.

---

## 0. Verified Local Tooling & Existing State

- **Icon Generation Tools (all available locally):**
  - `npx tauri icon` (`@tauri-apps/cli ^2`): accepts squared PNG or SVG with transparency and generates all Tauri bundle icons (`32x32.png`, `128x128.png`, `128x128@2x.png`, `icon.png`, `icon.ico`, `icon.icns`, Windows Square logos) directly into `src-tauri/icons/`.
  - `/usr/bin/rsvg-convert` and `/usr/bin/magick` are also available for high-precision SVG-to-1024px PNG rasterization prior to `npx tauri icon` if desired.
- **Release Profile (`src-tauri/Cargo.toml`):**
  - `[profile.release]` already specifies `codegen-units = 1`, `lto = true`, `opt-level = 3`, `panic = "abort"`, and `strip = true` (optimal balance of stripped size + full Argon2id speed).
- **Docs:**
  - `README.md` is currently the default 7-line Tauri starter template.
  - `LICENSE` does not yet exist.

---

## 1. Persistent Non-Sensitive App Config (`src-tauri/src/config.rs`)

### Schema & Strict Security Boundary

```rust
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub auto_lock_secs: u64,
    pub clipboard_clear_secs: u64,
    pub close_to_tray: bool,
}
```

- `Default`: `auto_lock_secs = 300`, `clipboard_clear_secs = 20`, `close_to_tray = true`.
- **Security invariant:** `AppConfig` stores **only** these three non-sensitive numeric/boolean preferences—never master passwords, keys, vault entries, or group/entry metadata.

### Path Resolution & Atomic Disk I/O
- `pub fn default_config_path() -> Result<PathBuf, VaultError>`:
  - Reads `$XDG_CONFIG_HOME` -> `<XDG_CONFIG_HOME>/noxis/config.json`.
  - Fallback `$HOME` -> `<HOME>/.config/noxis/config.json`.
  - Delegates to pure helper `resolve_config_path(Option<&OsStr>, Option<&OsStr>)` (safe & race-free in Rust 2024 unit tests).
- `pub fn load_config(path: &Path) -> AppConfig`:
  - If the file does not exist, cannot be read, or contains malformed JSON, falls back gracefully to `AppConfig::default()` so startup never fails.
- `pub fn save_config(path: &Path, config: &AppConfig) -> Result<(), VaultError>`:
  - Serializes pretty JSON (`serde_json::to_vec_pretty(config)`).
  - If parent directory does not already exist, creates it with `0o700` on Unix (never mutating pre-existing parent dirs).
  - Writes to a unique same-directory `.config.json.<hex>.tmp` opened with `O_EXCL` + mode `0o600`, calls `sync_all()`, atomically `fs::rename(&tmp_path, path)`, best-effort `fsync` on parent dir, and removes `.tmp` on any failure.

### Startup & Command Wiring (`lib.rs`, `state.rs`, `clipboard.rs`, `commands.rs`)
- Manage `ConfigStore` (wrapping `config_path: PathBuf` + `Mutex<AppConfig>`) in Tauri `Builder` so concurrent/back-to-back config updates are strictly serialized and never clobber each other:
  - At startup in `lib.rs`, load `AppConfig` from `default_config_path()` (falling back to defaults if unavailable).
  - Seed initial `AppState` (`auto_lock_secs`, `close_to_tray`) via `AppState::with_config(vault_path, auto_lock_secs, close_to_tray)` and `ClipboardState::with_clear_secs(clipboard_clear_secs)`.
  - Unit tests use isolated `TempDirGuard` directories and pure path helpers so they never touch `$HOME/.config/noxis/config.json`.
- Update `set_auto_lock_timeout`, `set_clipboard_clear_timeout`, and `set_close_to_tray`:
  - Persist `AppConfig` atomically **disk-first** via `ConfigStore::update_and_save(...)` (returning `Result<(), VaultError>`), and only commit the new value to `AppState` / `ClipboardState` after disk persistence succeeds so in-memory and on-disk settings never desync.

---

## 2. Read-Only Vault Storage Info in Settings

- **Backend (`src-tauri/src/state.rs`):**
  - Add `pub vault_path: String` to `VaultStatus` (populated from `self.vault_path.to_string_lossy().into_owned()`).
- **Frontend (`src/types.ts`, `src/ui/views/workspace.ts`, `src/ui/views/settings.ts`, `src/styles.css`):**
  - Add `vault_path: string` to `VaultStatus` in `src/types.ts` and pass `vaultPath` from `workspace.ts` into `openSettingsModal(...)`.
  - Ensure all settings IPC handlers (`setAutoLockTimeout`, `setClipboardClearTimeout`, `setCloseToTray`) surface errors via toast without desyncing the active segmented control state.
  - Add a quiet, read-only **Vault** section in `settings.ts`:
    - **Format:** `NOXS v1 · Argon2id + AES-256-GCM`
    - **Location:** `vault_path` rendered via `textContent` in monospace with clean wrapping (`overflow-wrap: anywhere` without stretching the modal) and a 1-click **Copy** icon button calling `copyToClipboard(vaultPath, false)` (`sensitive: false`, no auto-clear timer).
  - Zero `innerHTML` usage.

---

## 3. Custom Noxis App & Tray Icon

- Create `packaging/linux/noxis.svg` (`512×512` geometric vector):
  - Matte charcoal rounded squircle (`#141416`) with a crisp `10px` subtle border (`#2E2E36`) so the silhouette remains sharp on both dark Waybar/Hyprland panels and light desktop themes.
  - Bold geometric padlock shackle & body in crisp off-white (`#F2F2F4`) with a centered restrained violet (`#9B6DFF`) keyhole accent — designed with generous proportions so it stays clearly legible at `16px`–`24px` system tray sizes as well as `128px`–`512px` launcher sizes.
- Rasterize cleanly via `rsvg-convert -w 1024 -h 1024` (temporary PNG in `/tmp`, removed after) and run `npx tauri icon` to regenerate all bundle icons in `src-tauri/icons/` (`32x32.png`, `128x128.png`, `128x128@2x.png`, `icon.png`, `icon.ico`, `icon.icns`, etc.), replacing all default Tauri scaffold icons.

---

## 4. Linux Packaging & Repository Documentation

- **`src-tauri/Cargo.toml`:**
  - Keep existing `[profile.release]` (`opt-level = 3`, `lto = true`, `codegen-units = 1`, `panic = "abort"`, `strip = true`) and update `[package]` `description` & `license = "MIT"`.
- **`packaging/linux/noxis.desktop`:**
  - Standard Freedesktop desktop entry (`Name=Noxis`, `Comment=Local-first encrypted password manager`, `Exec=noxis`, `Icon=noxis`, `Categories=Utility;Security;`, `StartupWMClass=noxis`, `Terminal=false`, `Type=Application`).
- **`packaging/linux/PKGBUILD`:**
  - Clean Arch / CachyOS `PKGBUILD` template with `depends=('webkit2gtk-4.1' 'gtk3' 'wl-clipboard')`, `makedepends=('rust' 'cargo' 'nodejs' 'npm')`, running `npm ci && npm run build` before `cargo build --release --manifest-path src-tauri/Cargo.toml` so `dist/` is embedded, and installing `/usr/bin/noxis`, `/usr/share/icons/hicolor/scalable/apps/noxis.svg`, `/usr/share/icons/hicolor/{32x32,128x128}/apps/noxis.png`, and `/usr/share/applications/noxis.desktop`.
- **`README.md`:**
  - Concise, technical README covering Noxis overview, cryptographic & security architecture (`NOXS v1`, Argon2id `64 MiB / t=3 / p=1`, AES-256-GCM + header AAD, `zeroize`, atomic `0600` disk I/O, Wayland `--sensitive` clipboard + smart auto-clear), feature summary, Hyprland floating windowrule snippet (plus how to verify the window class/title with `hyprctl clients`), and dev/release build commands (`npm run build` before `cargo build --release`).
- **`LICENSE`:**
  - Standard MIT License (`Copyright (c) 2026 Fajar Adillah Darwis`).

---

## 5. Test & Verification Plan (Phase 2)

### New Rust Unit Tests (`src-tauri/src/config.rs`)
1. `missing_config_returns_defaults`
2. `save_and_load_config_roundtrip_and_permissions` (verifies exact roundtrip, `0o600` file perms, `0o700` on newly created parent dir, zero `.tmp` files)
3. `corrupted_config_falls_back_to_defaults`
4. `default_config_path_resolution` (`$XDG_CONFIG_HOME` vs `$HOME/.config` fallback)

### Full Verification Suite
1. `npx tsc --noEmit`
2. `npm run build` (must run before `cargo build --release` so `dist/` is up to date)
3. `cargo check --manifest-path src-tauri/Cargo.toml`
4. `cargo test --manifest-path src-tauri/Cargo.toml` (all 26 existing tests + 4 new `config` tests = 30 tests)
5. `cargo build --release --manifest-path src-tauri/Cargo.toml` (verify zero warnings and report final stripped binary size of `src-tauri/target/release/noxis`)
