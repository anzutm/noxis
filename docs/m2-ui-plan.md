# Stage 3 (m2): Minimalist Desktop UI (Dark & Light Modes) — Implementation Plan

> **Status: Completed** — Implemented, polished (matte neutral graphite Dark Mode & neutral stone Light Mode, responsive Hyprland/desktop proportions, `[hidden]` generator preview fix), and verified with `tsc`, `vite build`, `cargo check`, and `cargo test`.

## Scope & Boundaries

This plan covers **Stage 3 (`m2`)** of Noxis: a sharp, offline-first, Vanilla TypeScript + CSS desktop UI wired directly to the `m1` Tauri v2 IPC backend, with full Dark & Light mode support.

- **In scope (`m2`):**
  - `index.html` (zero-flicker theme boot script, clean app shell, title `"Noxis"`)
  - `src/styles.css` (complete Dark/Light CSS token system + precision desktop layout styles)
  - `src/types.ts`, `src/main.ts`
  - `src/api/vault.ts` (typed IPC wrappers + `"vault-locked"` event listener + structured error parsing)
  - `src/lib/theme.ts`, `src/lib/clipboard.ts`, `src/lib/strength.ts`
  - `src/ui/icons.ts`, `src/ui/toast.ts`, `src/ui/modal.ts` (shared confirm dialog primitive)
  - `src/ui/views/auth.ts`, `src/ui/views/workspace.ts`, `src/ui/views/settings.ts`
  - `src-tauri/tauri.conf.json` (window title, dimensions, min dimensions, resizable)
  - Removal of unused Tauri scaffold assets (`src/assets/tauri.svg`, `src/assets/typescript.svg`, `src/assets/vite.svg`)
- **Out of scope:**
  - Rust backend source files (`src-tauri/src/*`), `src-tauri/Cargo.toml`, `src-tauri/Cargo.lock`, `src-tauri/capabilities/default.json`
  - `wl-copy` CLI integration and system tray (Stage 4 / `m3`)
  - Third-party JS/CSS frameworks, icon libraries, or external CDN fonts/assets

---

## 0. Backend IPC & Capabilities Verification

Verified directly against `src-tauri/src/{commands,state,error,generator}.rs`, `src-tauri/capabilities/default.json`, `src-tauri/gen/schemas/desktop-schema.json`, and `@tauri-apps/api 2.13.0`:

### Capabilities Verification

- `src-tauri/capabilities/default.json` already grants `"core:default"`.
- Verified in `src-tauri/gen/schemas/desktop-schema.json`: `"core:default"` includes `"core:event:default"`, which grants `allow-listen`, `allow-unlisten`, `allow-emit`, and `allow-emit-to`.
- **Result:** No changes to `src-tauri/capabilities/default.json` are needed for `listen<VaultLockedPayload>("vault-locked", ...)`.

### Exact IPC Contract (Command Names, Parameter Casing & DTO Shapes)

In Tauri v2, top-level `#[tauri::command]` argument names are automatically mapped from Rust `snake_case` to JS `camelCase`, while inner serde struct fields remain exact Rust `snake_case` (none of our Rust DTOs use `#[serde(rename_all = "camelCase")]`):

| Rust Command             | JS `invoke` Args                                   | Return Type      |
| ------------------------ | -------------------------------------------------- | ---------------- |
| `vault_status`           | _(none)_                                           | `VaultStatus`    |
| `init_vault`             | `{ masterPassword: string }`                       | `VaultStatus`    |
| `unlock_vault`           | `{ masterPassword: string }`                       | `VaultStatus`    |
| `lock_vault`             | _(none)_                                           | `void`           |
| `touch_activity`         | _(none)_                                           | `void`           |
| `set_auto_lock_timeout`  | `{ seconds: number }`                              | `void`           |
| `list_entries`           | _(none)_                                           | `EntrySummary[]` |
| `get_entry_secret`       | `{ id: string }`                                   | `EntryDetail`    |
| `upsert_entry`           | `{ input: UpsertEntryInput }`                      | `EntrySummary`   |
| `delete_entry`           | `{ id: string }`                                   | `void`           |
| `change_master_password` | `{ currentPassword: string, newPassword: string }` | `void`           |
| `generate_password`      | `{ options: PasswordGenOptions \| null }`          | `string`         |

**Exact DTO Field Names (`snake_case`):**

- `VaultStatus`: `{ exists: boolean; unlocked: boolean; entry_count: number; auto_lock_secs: number }`
- `EntrySummary`: `{ id: string; title: string; username: string; url: string | null; tags: string[]; created_at: number; updated_at: number }` _(no `password`, no `notes`)_
- `EntryDetail`: `{ id: string; title: string; username: string; password: string; url: string | null; notes: string | null; tags: string[]; created_at: number; updated_at: number }`
- `UpsertEntryInput`: `{ id: string | null; title: string; username: string; password: string; url: string | null; notes: string | null; tags: string[] }`
- `PasswordGenOptions`: `{ length: number; uppercase: boolean; lowercase: boolean; digits: boolean; symbols: boolean; exclude_ambiguous: boolean }`
- `VaultErrorPayload`: `{ code: VaultErrorCode; message: string }`
- `VaultLockedPayload` (event `"vault-locked"`): `{ reason: "auto_lock" | "manual" }`

---

## 1. Visual Direction & Anti-AI-Slop Guardrails

**Noxis** is designed as a restrained, high-craft native Linux/desktop utility (inspired by Linear, 1Password desktop, and Wayland/Hyprland minimalism):

- **No decorative fluff:** Zero purple/cyan/indigo neon gradients, glowing orbs, mesh backgrounds, glassmorphism blur layers, SaaS marketing taglines, illustrations, or emoji UI icons.
- **Depth via surface stepping + 1px hairlines:** Clear visual hierarchy comes from stepped neutral surfaces (`app` -> `sidebar` -> `surface` -> `elevated`) separated by crisp `1px` borders, reserving subtle shadows strictly for floating modals/toasts.
- **Color discipline:** Matte neutral graphite dark surfaces (`#141416` / `#111113` / `#1A1A1D`) and neutral stone light surfaces (`#F5F5F6` / `#EEEEF0` / `#FFFFFF`), high-contrast monochrome primary buttons (`#F2F2F4` on `#141416` in dark; `#161618` on `#FFFFFF` in light), **one restrained flat violet accent** (`#9B6DFF` / `#7C3AED`) for brand lock glyphs, focus rings, sliders, and toggles, plus muted semantic colors (green/amber/red) strictly for password strength and destructive actions.
- **Typography:**
  - UI sans: `"Neue Montreal", "Inter", "SF Pro Text", system-ui, -apple-system, sans-serif`
  - Monospace: `"JetBrains Mono", "Fira Code", ui-monospace, SFMono-Regular, Menlo, monospace`
  - `font-variant-numeric: tabular-nums` for passwords, length readouts, counts, and timestamps.
- **Iconography:** Uniform `1.5px`-stroke inline SVGs (`16px` default, `18px` header/brand) in `src/ui/icons.ts` using `currentColor`.
- **Density, Motion & Native Chrome Feel:** Compact desktop proportions (46px top utility bar, responsive `clamp(260px, 22vw, 340px)` entry sidebar, `8px` controls / `10px` entry pills / `12px` primary cards), subtle 120ms ease transitions only on border/background/opacity. Apply `user-select: none` on UI chrome (toolbar, sidebar rows, buttons, labels) while keeping `user-select: text` on selectable entry values and form inputs.

---

## 2. Dual Theme System (Dark & Light Mode)

Complete CSS custom property palette under `:root[data-theme="dark"]` (default) and `:root[data-theme="light"]`:

| Token                 | Dark (`data-theme="dark"`)   | Light (`data-theme="light"`) | Role                                                |
| --------------------- | ---------------------------- | ---------------------------- | --------------------------------------------------- |
| `--bg-app`            | `#141416`                    | `#F5F5F6`                    | Root window canvas                                  |
| `--bg-sidebar`        | `#111113`                    | `#EEEEF0`                    | Top bar & entry list column                         |
| `--bg-surface`        | `#1A1A1D`                    | `#FFFFFF`                    | Detail pane, auth card, modals                      |
| `--bg-elevated`       | `#222226`                    | `#F3F3F5`                    | Inputs, generator panel, segmented tracks           |
| `--bg-hover`          | `#26262B`                    | `#E8E8EC`                    | Subtle hover background                             |
| `--bg-active`         | `#2B2B31`                    | `#E2E2E7`                    | Selected entry pill / active segment                |
| `--border-subtle`     | `rgba(255, 255, 255, 0.065)` | `rgba(0, 0, 0, 0.075)`       | Structural 1px hairlines                            |
| `--border-strong`     | `rgba(255, 255, 255, 0.13)`  | `rgba(0, 0, 0, 0.14)`        | Input outlines, secondary buttons                   |
| `--text-primary`      | `#F2F2F4`                    | `#161618`                    | Primary headings, values, titles                    |
| `--text-secondary`    | `#9A9AA2`                    | `#5E5E66`                    | Labels, usernames, timestamps                       |
| `--text-muted`        | `#74747D`                    | `#84848D`                    | Placeholders, shortcut hints                        |
| `--btn-primary-bg`    | `#F2F2F4`                    | `#161618`                    | High-contrast monochrome primary CTA                |
| `--btn-primary-text`  | `#141416`                    | `#FFFFFF`                    | Primary CTA foreground                              |
| `--btn-primary-hover` | `#FFFFFF`                    | `#2A2A2E`                    | Primary CTA hover                                   |
| `--accent`            | `#9B6DFF`                    | `#7C3AED`                    | Flat restrained accent (brand glyph, focus, slider) |
| `--accent-soft`       | `rgba(155, 109, 255, 0.14)`  | `rgba(124, 58, 237, 0.10)`   | Subtle accent tint                                  |
| `--focus-ring`        | `rgba(155, 109, 255, 0.36)`  | `rgba(124, 58, 237, 0.28)`   | Keyboard `:focus-visible` ring                      |
| `--success`           | `#34C77B`                    | `#168A52`                    | Strong password / copied check                      |
| `--success-soft`      | `rgba(52, 199, 123, 0.13)`   | `rgba(22, 138, 82, 0.10)`    | Subtle success banner/pill                          |
| `--warning`           | `#E59438`                    | `#C27616`                    | Fair/Good password / auto-lock notice               |
| `--warning-soft`      | `rgba(229, 148, 56, 0.13)`   | `rgba(194, 118, 22, 0.11)`   | Subtle auto-lock notice background                  |
| `--danger`            | `#EF5350`                    | `#D13B3B`                    | Weak password / delete / error                      |
| `--danger-soft`       | `rgba(239, 83, 80, 0.13)`    | `rgba(209, 59, 59, 0.10)`    | Subtle error/danger tint                            |

- **Zero-Flicker Theme Boot:** Inline `<script>` inside `<head>` of `index.html` (before `<link rel="stylesheet">`) reads `localStorage.getItem("noxis-theme")`, validates `"dark" | "light"` (default `"dark"`), and sets `document.documentElement.dataset.theme` and `colorScheme` immediately.
- **Accessible Theme Toggle:** Present on the Auth view (top-right corner), in the Workspace top bar, and as a segmented Dark / Light control inside the Settings modal; all stay synchronized via `theme.ts` listener callbacks.

---

## 3. Modular Frontend Architecture (`src/`)

1. **`src/types.ts`**
   - Exact TypeScript interfaces matching Rust DTOs (`VaultStatus`, `EntrySummary`, `EntryDetail`, `UpsertEntryInput`, `PasswordGenOptions`, `VaultErrorCode`, `VaultErrorPayload`, `VaultLockedPayload`, `ThemeMode`).
2. **`src/api/vault.ts`**
   - Typed `invoke` wrappers for all 12 commands using verified camelCase top-level args and snake_case DTO fields.
   - `onVaultLocked(handler: (payload: VaultLockedPayload) => void): Promise<UnlistenFn>` using `@tauri-apps/api/event`'s `listen`.
   - `parseVaultError(err: unknown): { code: string; message: string }` mapping Rust `{ code, message }` payloads to concise, clean user-facing strings (e.g., `WRONG_PASSWORD_OR_CORRUPTED` -> `"Incorrect master password."`, `VAULT_LOCKED` -> `"Vault is locked."`, etc.) without ever leaking sensitive details.
3. **`src/lib/theme.ts`**
   - `getTheme()`, `setTheme(mode)`, `toggleTheme()`, `subscribeTheme(fn)` — persists solely `"noxis-theme"` (`"dark" | "light"`) in `localStorage` and updates `document.documentElement.dataset.theme`.
4. **`src/lib/clipboard.ts`**
   - Single swappable `copyToClipboard(text: string): Promise<boolean>` wrapping `navigator.clipboard.writeText(text)` in `try/catch` and returning `false` cleanly if WebKitGTK denies clipboard access so the UI can show a clean error toast (designed to swap cleanly to Rust `wl-copy` + auto-clear in Stage 4 / `m3`).
5. **`src/lib/strength.ts`**
   - Pure, deterministic local password strength evaluator returning `{ score: 0 | 1 | 2 | 3 | 4; label: "" | "Weak" | "Fair" | "Good" | "Strong" }` based on length + character class variety (lowercase, uppercase, digits, symbols) and common repetition penalties.
6. **`src/ui/icons.ts`**
   - Inline SVG factory returning real `SVGSVGElement` nodes (via `document.createElementNS` or static safe icon templates with zero user data) with consistent `1.5px` stroke: `lock`, `unlock`, `eye`, `eyeOff`, `copy`, `check`, `plus`, `search`, `sliders`, `settings`, `sun`, `moon`, `trash`, `edit`, `refresh`, `key`, `x`.
7. **`src/ui/toast.ts`**
   - Minimalist bottom-right toast stack (`aria-live="polite"`), auto-dismissing after `2.2s`, crisp border + optional semantic icon (`info` / `success` / `error`).
8. **`src/ui/modal.ts`**
   - Reusable accessible modal container (`Esc` + backdrop click to close, focus management, clean teardown on vault lock) plus `showConfirmDialog(...)` used for destructive Delete confirmation (never `window.confirm`).
9. **`src/ui/views/auth.ts` — First-Run Setup & Unlock View**
   - Centered compact vault card (`max-width: 380px`) on `--bg-app` with top-right Dark/Light toggle button.
   - Minimalist Noxis wordmark + lock glyph.
   - **Setup mode (`!status.exists`):** Master Password input + Show/Hide toggle + 4-bar strength meter + Confirm Master Password input + validation (non-empty, passwords match) + `Create Vault` primary button with KDF loading state.
   - **Unlock mode (`status.exists && !status.unlocked`):** Subtle amber notice banner when `lockReason === "auto_lock"` (`"Vault locked due to inactivity"`), auto-focused Master Password field, Show/Hide toggle, Enter to submit, subtle loading state during Argon2id KDF, inline error banner on wrong password.
   - Explicit `destroy()` method clears all password input `.value` fields before detaching DOM.
10. **`src/ui/views/workspace.ts` — 2-Column Master–Detail Desktop Workspace**
    - **Top Utility Bar (44px):**
      - Compact search input (`Ctrl+K` or `/` when not in input) live-filtering `title`, `username`, `url`, `tags`, with clear `×` button.
      - Right cluster: `+ New` primary button (`Ctrl+N`), Settings icon button, Dark/Light toggle button, `Lock` button (`Ctrl+L`).
    - **Left Column (`276px` fixed, scrollable):**
      - Optional compact horizontal tag filter strip (only shown when entries have tags; `"All"` + unique sorted tags).
      - Entry list rendered strictly from `EntrySummary[]` (zero secrets in list memory): subtle monochrome 28px monogram badge (first char of title), `title`, `username`, up to 2 compact tag chips (`+N` overflow indicator).
      - Active row has crisp `--bg-active` background + `2px` left `--accent` bar.
      - Keyboard `ArrowUp` / `ArrowDown` navigation when browsing list (strictly guarded so `/`, `ArrowUp`, and `ArrowDown` never hijack typing inside `<input>`/`<textarea>` or when a modal is open; `Ctrl+K`, `Ctrl+N`, and `Ctrl+L` call `preventDefault()`); clean empty vault state (`"No entries yet"` + `+ New Entry`) and no-match filter state.
    - **Right Column (Flexible Detail & Editor Pane):**
      - **Idle Empty State:** Quiet centered lock mark + keyboard shortcut cheatsheet (`Ctrl+N` New entry, `Ctrl+K` Search, `Ctrl+L` Lock).
      - **View Mode:** Fetches `EntryDetail` on demand via `get_entry_secret(id)` guarded by a monotonic `detailRequestSeq` token (prevents stale responses from rendering if user switches entries or locks mid-request). Displays:
        - Header with monogram, entry title, tags, and top-right `Edit` + `Delete` buttons.
        - Clean grouped field rows: Username (1-click copy), Password (masked `••••••••••••` by default, monospace, Reveal/Hide toggle, 1-click copy), URL (only if present, 1-click copy), Notes (only if present, monospace `pre-wrap` block with copy button), and subtle tabular-nums Created / Updated timestamps.
        - Delete opens an in-app confirmation modal (`showConfirmDialog`), calls `delete_entry(id)`, refreshes list, and clears detail state.
      - **Create / Edit Mode:** Clean structured form (`Title` required, `Username`, `Password` with Reveal/Hide + 4-bar strength meter + `Generate` toggle button, `URL`, `Tags` comma-separated, `Notes` textarea) + `Cancel` / `Save` actions (with saving spinner during KDF/disk write). Input normalization before `upsert_entry`: empty or whitespace-only `url` and `notes` are sent as `null` (never `""`), and comma-separated `tags` are trimmed, filtered of empties, and deduplicated.
      - **Inline Collapsible Password Generator Panel:** Wired to Rust `generate_password` IPC:
        - Instant monospace preview + Regenerate button + `Use Password` apply button.
        - Length range slider (`8–64`, default `20`, tabular-nums readout).
        - Crisp toggle checkboxes for Uppercase (`A-Z`), Lowercase (`a-z`), Digits (`0-9`), Symbols (`!@#`), and Exclude Ambiguous (`Il1O0|`).
        - Guards against unchecking the last remaining character set (inline hint / disabled last toggle).
    - Explicit `wipeAndDestroy()` method clears all in-memory entry arrays, nulls `selectedDetail`, wipes every `<input>`/`<textarea>` `.value`, increments `detailRequestSeq` to invalidate any in-flight `get_entry_secret`, removes keyboard listeners, and closes any open modal.
11. **`src/ui/views/settings.ts` — Settings Modal**
    - Opened from Workspace header button, closed via `×`, backdrop click, or `Esc`.
    - **Appearance:** Segmented `Dark` / `Light` theme control.
    - **Security — Auto-Lock:** Segmented/radio-style options (`1 min` = `60`, `5 min` = `300`, `15 min` = `900`, `30 min` = `1800`, `Never` = `0`) wired to `set_auto_lock_timeout` with instant status sync & toast.
    - **Security — Change Master Password:** Form with `Current Password`, `New Password` (with 4-bar strength meter), `Confirm New Password`, Show/Hide toggles, inline validation & error handling, KDF loading state, calls `change_master_password`, wipes form fields on success/close.
12. **`src/main.ts` — Application Controller**
    - Boots theme (`initTheme()`), mounts root container, subscribes to `"vault-locked"` event once at startup.
    - Queries `vault_status()` on boot: renders Auth view (`setup` or `unlock`) or Workspace view if already unlocked.
    - Manages session epoch counter (`sessionEpoch`) so any stale async response after lock is discarded.
    - Attaches throttled activity heartbeat (`pointerdown` and `keydown` listeners calling `touch_activity()` at most once every `20_000ms` while unlocked; detached immediately on lock).
    - On `"vault-locked"` (manual or auto-lock) or `VAULT_LOCKED` IPC error: immediately calls `workspace.wipeAndDestroy()`, closes Settings/Confirm modals, increments `sessionEpoch`, and mounts Auth Unlock view (passing `reason` so `"auto_lock"` shows the inactivity notice).

---

## 4. Frontend Security Invariants

1. **Strict XSS Prevention:** Zero interpolation of vault data (`title`, `username`, `password`, `url`, `notes`, `tags`) into `innerHTML`. Every dynamic text node uses `textContent` and every input uses `.value`. Static SVG icons use fixed compile-time SVG paths only.
2. **Immediate Secret Scrubbing on Lock:** On manual `lock_vault` or `"vault-locked"` event:
   - Nulls `entries`, `selectedDetail`, and any editor/generator buffers in JS state.
   - Overwrites `.value = ""` on every mounted `<input>` and `<textarea>` before removing DOM nodes.
   - Increments `sessionEpoch` / `detailRequestSeq` so any in-flight `get_entry_secret` promise resolves into a no-op.
   - Closes Settings and Delete confirmation modals immediately.
3. **Minimal Secret Exposure in Memory:** Entry list renders strictly from `EntrySummary[]`; secrets are only fetched for the single actively viewed entry via `get_entry_secret(id)` and cleared as soon as the user navigates away or locks.
4. **Throttled Activity Heartbeat:** Calls `touch_activity` at most once per 20 seconds on user pointer/keyboard interaction while unlocked so active usage never triggers premature auto-lock.
5. **Web Storage Discipline:** Only `"noxis-theme"` (`"dark" | "light"`) is ever read/written in `localStorage`. Zero vault metadata, entries, or passwords ever touch `localStorage` or `sessionStorage`.
6. **Input Hygiene:** All password and secret inputs set `autocomplete="off"`, `autocorrect="off"`, `autocapitalize="off"`, `spellcheck="false"`.

---

## 5. Window & Asset Cleanup

- Update `src-tauri/tauri.conf.json` -> `app.windows[0]` (verified valid Tauri v2 `WindowConfig` camelCase keys):
  ```json
  {
    "title": "Noxis",
    "width": 980,
    "height": 660,
    "minWidth": 760,
    "minHeight": 520,
    "resizable": true
  }
  ```
- Remove unused Tauri scaffold assets: `src/assets/tauri.svg`, `src/assets/typescript.svg`, `src/assets/vite.svg`.

---

## 6. Verification (Completed)

All verification checks passed with zero warnings/errors:

- [x] `npx tsc --noEmit`
- [x] `npm run build`
- [x] `cargo check --manifest-path src-tauri/Cargo.toml`
- [x] `cargo test --manifest-path src-tauri/Cargo.toml` (18/18 passed)
- [x] Zero `innerHTML` or `window.confirm` usage in `src/`
