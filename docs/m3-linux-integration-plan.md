# Stage 4 (m3): Native Linux Integration (Smart Clipboard `wl-copy` + Auto-Clear & System Tray) — Implementation Plan

## Scope & Boundaries

This plan covers **Stage 4 (`m3`)** of Noxis: Wayland-native smart clipboard (`wl-copy` / `wl-paste`) with timed auto-clear and lock/quit scrubbing, native Linux system tray integration (`TrayIconBuilder` + `linux-ksni` StatusNotifierItem for Hyprland/Waybar), close-to-tray behavior, and minimal frontend integration.

- **In scope (`m3`):**
  - `src-tauri/Cargo.toml`: enable Tauri built-in features `["tray-icon", "linux-ksni"]` (zero external crates added).
  - `src-tauri/src/error.rs`: add `ClipboardError(String)` (static/safe messages only) with code `"CLIPBOARD_ERROR"`.
  - `src-tauri/src/clipboard.rs`: Wayland `wl-copy`/`wl-paste` backend (strictly `stdin`/`stdout` piped), `ClipboardState`, `ClipboardBackend` trait for deterministic unit tests, smart auto-clear timer, `"clipboard-cleared"` event emission.
  - `src-tauri/src/tray.rs`: `setup_tray`, `sync_tray_state`, `toggle_main_window`, `WindowEvent::CloseRequested` close-to-tray handler.
  - `src-tauri/src/state.rs`: add `close_to_tray: bool` (default `true`) and include `clipboard_clear_secs` & `close_to_tray` in `VaultStatus` (or status builder), wire lock/auto-lock transitions to smart-clear clipboard and sync tray state.
  - `src-tauri/src/commands.rs`: add `copy_to_clipboard`, `clear_clipboard`, `set_clipboard_clear_timeout`, `set_close_to_tray`, and sync tray + clipboard on `init_vault`, `unlock_vault`, `lock_vault`.
  - `src-tauri/src/lib.rs`: register `pub mod clipboard;` and `pub mod tray;`, manage `ClipboardState`, set up tray & window close handler, register all 16 IPC commands.
  - `src/types.ts`, `src/api/vault.ts`, `src/lib/clipboard.ts`, `src/main.ts`, `src/ui/views/workspace.ts`, `src/ui/views/settings.ts`.
- **Out of scope:** Third-party frontend frameworks, X11-only clipboard daemons, or weakening any `m0`/`m1`/`m2` cryptographic, zeroization, or XSS invariant.

---

## 0. Environment & Tauri Feature Verification

Verified read-only on this Linux Wayland system:

- **Wayland Clipboard Binaries:**
  - `/usr/bin/wl-copy` and `/usr/bin/wl-paste` — **`wl-clipboard 2.3.0`**.
  - Verified flags: `--clear` (`-c`), `--sensitive` (hints clipboard history managers such as `cliphist` on Hyprland to skip storing the secret while keeping standard `text/plain` pasting intact), `--no-newline` on `wl-paste`.
  - **Fork/Pipe Caveat:** By default (without `-f`), `wl-copy` reads stdin, forks a background process to serve Wayland selection requests, and the parent exits immediately. Redirecting `.stdout(Stdio::null()).stderr(Stdio::null())` before calling `child.wait()` ensures Rust never hangs waiting for an inherited pipe EOF and never leaves zombie processes.
- **Tauri `2.13.1` Features (`src-tauri/Cargo.toml`):**
  - Currently `tauri = { version = "2", features = [] }` — `tray-icon` is **not** yet enabled.
  - Verified in `tauri-2.13.1/src/tray/mod.rs`: on Linux, `TrayIconEvent::Click` (left-click toggle) and dynamic tooltips require **`linux-ksni`** (pure-Rust D-Bus StatusNotifierItem, works natively on Hyprland/Waybar without legacy `libappindicator3`).
  - `app.default_window_icon()` returns the compile-time bundled icon from `tauri::generate_context!()` without needing `image-png`.
  - **Required minimal Cargo change:**
    ```toml
    tauri = { version = "2", features = ["tray-icon", "linux-ksni"] }
    ```

---

## 1. Smart Linux Clipboard (`src-tauri/src/clipboard.rs`)

### Internal Backend Abstraction (for Unit Tests)

```rust
pub(crate) trait ClipboardBackend: Send + Sync + 'static {
    fn copy(&self, data: &[u8], sensitive: bool) -> Result<(), VaultError>;
    fn paste(&self) -> Result<Option<Zeroizing<Vec<u8>>>, VaultError>;
    fn clear(&self) -> Result<(), VaultError>;
}
```

- **`WaylandClipboardBackend` (production):**
  - `copy(data, sensitive)`:
    - Spawns `wl-copy` with `.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null())`.
    - When `sensitive == true`, passes `--sensitive` (still serves standard `text/plain` while signaling Wayland clipboard history managers not to persist the secret).
    - **NEVER** passes `data` as a CLI argument (prevents `/proc/<pid>/cmdline` leaks).
    - Writes `data` to `stdin`, explicitly drops `stdin` to send EOF, and awaits `child.wait()`.
    - Maps missing binary (`ErrorKind::NotFound`) to `VaultError::ClipboardError("wl-copy not found in PATH")`, and non-zero exit to `VaultError::ClipboardError("wl-copy failed")`.
  - `paste()`:
    - Runs `wl-paste --no-newline` with `.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null())`.
    - If clipboard is empty (non-zero exit when nothing is copied), returns `Ok(None)`.
    - Otherwise wraps `output.stdout` in `Zeroizing::new(output.stdout)` and returns `Ok(Some(...))`.
  - `clear()`:
    - Runs `wl-copy --clear` with `.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())` and awaits `child.status()`.

### `ClipboardState` & Smart Auto-Clear

```rust
pub const DEFAULT_CLIPBOARD_CLEAR_SECS: u64 = 20;
pub const CLIPBOARD_CLEARED_EVENT: &str = "clipboard-cleared";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ClipboardClearedPayload {
    pub reason: &'static str, // "timeout" | "vault_locked" | "manual"
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CopyClipboardResult {
    pub cleared_in_secs: Option<u64>,
}
```

- `ClipboardState` holds `backend: Arc<dyn ClipboardBackend>` and `inner: Mutex<ClipboardInner>`:
  - `last_secret: Option<Zeroizing<Vec<u8>>>` — populated **only** when `sensitive == true`; zeroized immediately on replacement or clear.
  - `copy_gen: u64` — monotonically incremented on every `copy` and `clear` so any older pending timer becomes a no-op.
  - `clear_after_secs: u64` — default `20`; `0` disables scheduled auto-clear.
- **Copy flow (`copy(&self, text: Zeroizing<String>, sensitive: bool, app: Option<AppHandle>)`):**
  1. Execute `self.backend.copy(text.as_bytes(), sensitive)?` (offloaded via `spawn_blocking` at the IPC command boundary).
  2. Lock `inner`, increment `copy_gen`:
     - If `sensitive`: store `last_secret = Some(Zeroizing::new(text.as_bytes().to_vec()))`.
     - If `!sensitive`: clear/zeroize `last_secret = None` (since the clipboard now holds non-secret text, no prior secret lingers in RAM) and do **not** arm a clear timer.
  3. If `sensitive && clear_after_secs > 0`:
     - Spawn a lightweight background timer thread (sleeping `Duration::from_secs(clear_after_secs)`) that calls `smart_clear_if_generation(expected_gen, "timeout", app_handle)`.
     - Return `CopyClipboardResult { cleared_in_secs: Some(clear_after_secs) }`.
  4. Otherwise return `CopyClipboardResult { cleared_in_secs: None }`.
- **Smart Clear flow (`smart_clear(&self, expected_gen: Option<u64>, reason: &'static str) -> bool`):**
  1. Acquire `inner`:
     - If `expected_gen` is `Some(g)` and `inner.copy_gen != g`, return `false` (cancelled by a newer copy/clear).
     - Take `expected_secret = inner.last_secret.take()` (if `None`, return `false`).
  2. Release `inner` before invoking external process:
     - Read current clipboard via `self.backend.paste()` (into `Zeroizing<Vec<u8>>`).
     - Compare with `expected_secret` using constant-time equality (`pub(crate) fn constant_time_eq` exposed from `state.rs`).
     - **Only if equal**, call `self.backend.clear()` and return `true` (caller emits `"clipboard-cleared"` with `{ reason }`).
     - If not equal (user copied something else), do **not** wipe their clipboard; `expected_secret` is dropped & zeroized cleanly.
- **Lock & Quit Coupling:**
  - On manual `lock_vault` and Tray `Lock Vault`: zeroize `AppState`, emit `"vault-locked"`, and sync tray immediately, offloading `smart_clear` subprocess I/O off the main thread via `spawn_blocking`.
  - On background auto-lock: runs `smart_clear` on the watcher thread alongside lock + tray sync.
  - On Tray `Quit` and non-tray `CloseRequested`: run `smart_clear` **synchronously** before exiting so `wl-copy --clear` reliably completes before process termination.

---

## 2. System Tray Integration (`src-tauri/src/tray.rs`)

### Tray Menu & Interactions

Using `tauri::tray::{TrayIconBuilder, TrayIconEvent, MouseButton, MouseButtonState}` and `tauri::menu::{Menu, MenuItem, PredefinedMenuItem}`:

- **Tray ID:** `"noxis-tray"`
- **Icon:** `app.default_window_icon().cloned()`
- **Tooltip:** `"Noxis — Locked"` (initial) / `"Noxis — Unlocked"` (updated dynamically via `sync_tray_state`).
- **Menu items:**
  1. `"show_hide"` — `"Show / Hide Noxis"` -> calls `toggle_main_window(&app)` (if `window.is_visible() == Ok(true)`, `window.hide()`; else `window.show()`, `window.unminimize()`, `window.set_focus()`).
  2. `"lock_vault"` — `"Lock Vault"` (disabled initially; enabled only when unlocked) -> locks `AppState`, smart-clears clipboard, emits `"vault-locked"` (`reason: "manual"`), syncs tray state.
  3. `PredefinedMenuItem::separator(app)`
  4. `"quit"` — `"Quit"` -> locks `AppState`, smart-clears clipboard, calls `app.exit(0)`.
- **Tray icon click:** Set `.show_menu_on_left_click(false)` on `TrayIconBuilder` so left-clicking (`TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. }`) cleanly triggers `toggle_main_window(&app)` while right-click opens the tray menu.
- **Tray state handle (`TrayState` managed by Tauri):**
  - Stores `lock_item: MenuItem<Wry>` (or looks up tray by ID `"noxis-tray"`) so `sync_tray_state(app, unlocked)` updates `lock_item.set_enabled(unlocked)` and `tray.set_tooltip(Some(...))` from any command or background auto-lock tick.
- **Close-to-Tray (`on_window_event` in `lib.rs`):**
  - Intercepts `WindowEvent::CloseRequested { api, .. }` on the `"main"` window:
    - If `app.state::<AppState>().close_to_tray()` is `true` (default): `api.prevent_close(); let _ = window.hide();`.
    - If `false`: locks `AppState`, smart-clears clipboard, and allows normal close/exit.

---

## 3. IPC & State Updates (`state.rs`, `commands.rs`, `error.rs`, `lib.rs`)

- **`VaultError` (`src-tauri/src/error.rs`):**
  - Add `ClipboardError(String)` -> code `"CLIPBOARD_ERROR"`.
- **`VaultStatus` (`src-tauri/src/state.rs`):**
  - Extend with `clipboard_clear_secs: u64` and `close_to_tray: bool` (or populate `clipboard_clear_secs` in `commands::vault_status` / `init_vault` / `unlock_vault` from `ClipboardState` so the frontend always has the full settings snapshot on boot and unlock!).
- **New IPC Commands (`src-tauri/src/commands.rs`):**
  - `copy_to_clipboard(text: String, sensitive: bool, app: AppHandle, clipboard: State<'_, ClipboardState>) -> Result<CopyClipboardResult, VaultError>` (wraps `text` in `Zeroizing`, runs `wl-copy` on `spawn_blocking`).
  - `clear_clipboard(app: AppHandle, clipboard: State<'_, ClipboardState>) -> Result<bool, VaultError>` (runs smart clear on `spawn_blocking`).
  - `set_clipboard_clear_timeout(seconds: u64, clipboard: State<'_, ClipboardState>)`
  - `set_close_to_tray(enabled: bool, state: State<'_, AppState>)`
- **Tauri v2 JS Parameter Casing (verified):**
  - `copy_to_clipboard`: `{ text: string, sensitive: boolean }` -> `{ cleared_in_secs: number | null }`
  - `clear_clipboard`: *(none)* -> `boolean`
  - `set_clipboard_clear_timeout`: `{ seconds: number }` -> `void`
  - `set_close_to_tray`: `{ enabled: boolean }` -> `void`
  - Event `"clipboard-cleared"`: `{ reason: "timeout" | "vault_locked" | "manual" }`

---

## 4. Minimal Frontend Integration (`src/`)

- **`src/types.ts`:**
  - Add `clipboard_clear_secs: number` and `close_to_tray: boolean` to `VaultStatus`.
  - Add `CopyClipboardResult` (`{ cleared_in_secs: number | null }`), `ClipboardClearedPayload` (`{ reason: "timeout" | "vault_locked" | "manual" }`), and `"CLIPBOARD_ERROR"` to `VaultErrorCode`.
- **`src/api/vault.ts`:**
  - Add typed wrappers `copyToClipboardIpc`, `clearClipboardIpc`, `setClipboardClearTimeout`, `setCloseToTray`, and `onClipboardCleared`.
  - Map `"CLIPBOARD_ERROR"` cleanly in `parseVaultError`.
- **`src/lib/clipboard.ts`:**
  - Replace `navigator.clipboard.writeText` with `copyToClipboard(text: string, sensitive = false): Promise<{ ok: boolean; clearedInSecs: number | null; error?: string }>` calling Rust `copy_to_clipboard`.
- **`src/ui/views/workspace.ts`:**
  - Pass `sensitive: true` when copying Password or Notes; `sensitive: false` when copying Username or URL.
  - Toast feedback: `"Password copied · clears in 20s"` (when `clearedInSecs` is set) or `"Password copied"` (when disabled); `"Username copied"` / `"URL copied"` for non-sensitive fields.
  - Pass `clipboardClearSecs` & `closeToTray` into Settings modal and keep them updated on change.
- **`src/main.ts`:**
  - Subscribe once to `onClipboardCleared((payload) => { if (payload.reason === "timeout") showToast("Clipboard cleared", "info"); })`.
- **`src/ui/views/settings.ts`:**
  - Under **Security**, add **Clipboard Auto-Clear** segmented control (`10s`, `20s`, `30s`, `60s`, `Off`) calling `setClipboardClearTimeout`.
  - Add **Desktop** section with **Close to System Tray** segmented control (`On`, `Off`) calling `setCloseToTray`.

---

## 5. Test & Verification Plan

1. **New Rust unit tests in `src-tauri/src/clipboard.rs` (using mock `ClipboardBackend`):**
   - `smart_clear_wipes_matching_secret_only`: clears when clipboard still matches `last_secret`, preserves clipboard when external text was copied.
   - `generation_cancellation_prevents_stale_clear`: rapid copy A followed by copy B prevents A's generation token from clearing B.
   - `non_sensitive_copy_clears_tracked_secret_and_disables_timer`: non-sensitive copy increments `copy_gen`, clears/zeroizes `last_secret`, and returns `cleared_in_secs: None`.
   - `lock_clear_wipes_active_secret_and_zeroizes`: lock-triggered smart clear wipes matching clipboard and leaves `last_secret` empty.
   - `timeout_zero_disables_scheduled_clear`: setting `clear_after_secs = 0` disables auto-clear (`cleared_in_secs: None`).
2. **Full verification commands:**
   - `npx tsc --noEmit`
   - `npm run build`
   - `cargo check --manifest-path src-tauri/Cargo.toml`
   - `cargo test --manifest-path src-tauri/Cargo.toml` (all 18 existing `m0`/`m1` tests + 5 new `m3` clipboard tests = 23 tests)
