# Stage 5 (m4): Custom Groups ("Other" Default) & Drag-and-Drop Entry Reordering — Implementation Plan

## Scope & Boundaries

This plan covers **Stage 5 (`m4`)** of Noxis: user-defined custom entry groups with `"Other"` as the reserved virtual fallback, full group CRUD (`create`, `rename`, `delete`), pointer-based drag-and-drop entry reordering and cross-group moving, and seamless integration into the existing Matte Neutral Graphite / Neutral Stone desktop UI.

- **In scope (`m4`):**
  - `src-tauri/src/vault.rs`: backward-compatible `group: Option<String>` on `VaultEntry`, `groups: Vec<String>` on `Vault`, updated `Zeroize` & `Debug` impls.
  - `src-tauri/src/state.rs`: DTO updates (`EntrySummary`, `EntryDetail`, `UpsertEntryInput`, `VaultStatus`), group normalization, disk-first `create_group`, `rename_group`, `delete_group`, `reorder_entries`, and unit tests.
  - `src-tauri/src/commands.rs` & `src-tauri/src/lib.rs`: register 4 new IPC commands (`create_group`, `rename_group`, `delete_group`, `reorder_entries`).
  - `src/types.ts` & `src/api/vault.ts`: updated TS DTOs and typed IPC wrappers.
  - `src/ui/icons.ts`: add `chevronDown`, `chevronRight`, `folder` (`1.5px`-stroke SVG icons).
  - `src/ui/views/workspace.ts` & `src/styles.css`: grouped sidebar (`GROUPS` header + `+`, collapsible custom groups + `Other`, inline create/rename, confirm delete), pointer-based drag-and-drop (WebKitGTK/Wayland-safe), Group selector in New/Edit form, Group badge in Detail header.
- **Out of scope:** Third-party drag-and-drop libraries, changes to `Cargo.toml` / `package.json`, or weakening any cryptographic, zeroization, clipboard, tray, or XSS invariant.

---

## 1. Vault Data Model & Backward Compatibility (`src-tauri/src/vault.rs`)

- **Schema additions (v1 backward-compatible):**
  - `VaultEntry`: add `#[serde(default)] pub group: Option<String>` (defaults to `None` when deserializing existing v1 vaults).
  - `Vault`: add `#[serde(default)] pub groups: Vec<String>` (defaults to `Vec::new()` when deserializing existing v1 vaults).
  - `VaultEntry::new(...)`: accepts `group: Option<String>` (or initializes via updated signature; update call sites in `state.rs` and existing tests).
- **Zeroization & Debug:**
  - `VaultEntry::zeroize(&mut self)`: also calls `self.group.zeroize()`.
  - `Vault::zeroize(&mut self)`: also calls `self.groups.zeroize()`.
  - `VaultEntry::fmt::Debug` and `Vault::fmt::Debug`: include `group` / `groups` (non-secret organizational metadata; `password` and `notes` remain `"[REDACTED]"`).
- **Reserved `"Other"` invariant:**
  - `"Other"` (case-insensitive) is reserved as the virtual fallback group for entries where `entry.group.is_none()`. It is **never** stored in `Vault.groups`.

---

## 2. Backend Session State & IPC Commands (`state.rs`, `commands.rs`, `lib.rs`)

All mutating operations enforce `m1` invariants: require unlocked session (`VaultLocked`), refresh `last_activity`, validate inputs, persist atomically **disk-first** via `spawn_blocking` before committing to RAM, and verify `session_gen` before commit.

### DTO Updates (`src-tauri/src/state.rs`)
- `EntrySummary`, `EntryDetail`, `UpsertEntryInput`: add `pub group: Option<String>` (and update `EntryDetail`/`UpsertEntryInput` `Zeroize` + `Debug` impls).
- `VaultStatus`: add `pub groups: Vec<String>` (populated from `session.vault.groups` when unlocked, empty `Vec` when locked) so `vault_status`, `init_vault`, and `unlock_vault` always deliver the ordered custom group list.

### Group Normalization Helper
- `normalize_group_for_vault(raw: Option<&str>, groups: &mut Vec<String>) -> Option<String>`:
  1. Trim whitespace; if `None`, empty, or `eq_ignore_ascii_case("other")`, return `None`.
  2. If `groups` already contains a case-insensitive match, return `Some(existing.clone())` (preserving canonical casing).
  3. Otherwise push `trimmed.to_string()` onto `groups` and return `Some(trimmed.to_string())`.
- `upsert_entry` calls `normalize_group_for_vault` so saving an entry with a new custom group automatically registers it in `Vault.groups`.

### New `AppState` Methods & IPC Commands

| Rust Command | JS `invoke` Args (camelCase) | Return Type | Behavior |
| --- | --- | --- | --- |
| `create_group` | `{ name: string }` | `string[]` | Trims `name`; rejects empty, `"Other"` (case-insensitive), or case-insensitive duplicate (`InvalidInput`); appends to `Vault.groups`, bumps `vault.updated_at`, saves disk-first, returns updated `groups`. |
| `rename_group` | `{ oldName: string, newName: string }` | `string[]` | Finds `old_name` in `Vault.groups` (else `InvalidInput`); trims `new_name`; rejects empty, `"Other"`, or case-insensitive collision with any *other* group (allows case-only rename like `"google"` -> `"Google"`); updates `Vault.groups` in place and updates `entry.group` on all matching entries, bumps `vault.updated_at`, saves disk-first, returns updated `groups`. |
| `delete_group` | `{ name: string }` | `string[]` | Finds `name` in `Vault.groups` (else `InvalidInput`); removes from `Vault.groups` and sets `entry.group = None` on all entries in that group (moving them safely to `"Other"` without deleting any accounts); bumps `vault.updated_at`, saves disk-first, returns updated `groups`. |
| `reorder_entries` | `{ orderedIds: string[], movedId: string \| null, targetGroup: string \| null }` | `EntrySummary[]` | Validates `ordered_ids` is an exact permutation of all existing entry IDs (same length, zero duplicates, zero missing/unknown IDs -> else `InvalidInput`). When `moved_id` is `Some(id)`, updates that entry's `group` using `normalize_group_for_vault(target_group.as_deref(), &mut candidate.groups)` (so `targetGroup: null` cleanly moves the entry to `"Other"` without serde `Option<Option<T>>` ambiguity!) and bumps `entry.updated_at`. Reorders `candidate.entries` to match `ordered_ids`, bumps `vault.updated_at`, saves disk-first, returns updated `Vec<EntrySummary>`. |

---

## 3. Sidebar Groups & Pointer-Based Drag-and-Drop UI (`src/ui/views/workspace.ts`, `src/ui/icons.ts`, `src/styles.css`)

### Sidebar Group Structure
- **Section Header (`GROUPS` + `+` button):**
  - Compact uppercase header at the top of the entry sidebar with a subtle `+` icon button.
  - Clicking `+` reveals a clean inline input row at the top of the list (`Enter` creates via `create_group`, `Esc` cancels).
- **Group Sections:**
  - Render each custom group from `groups` in order, followed by the default **`Other`** section (`group === null`).
  - Each group header includes:
    - Collapse/expand chevron (`chevronDown` / `chevronRight`) with per-session collapse state (`Set<string>` wiped on lock).
    - Group title (`textContent` only) + muted entry count (`tabular-nums`).
    - Subtle hover-revealed `Edit` (rename) and `Trash` (delete) icon buttons on **custom groups only** (`Other` has no rename/delete controls).
    - Rename switches the header cleanly into a small inline input (`Enter` calls `rename_group`, `Esc` cancels; never `window.prompt`); Delete opens the in-app `showConfirmDialog` explaining that entries will move safely to `Other` (no accounts deleted; never `window.confirm`) and calls `delete_group`.
    - When a group is renamed/deleted or an entry is moved across groups, immediately sync the open `EntryDetail` group badge if that entry is currently selected; saving an entry with a newly created group via `+ New group…` refreshes/syncs the sidebar `groups` state cleanly.
  - Expanded empty custom groups display a quiet `"Drop entry here"` placeholder row so newly created groups are immediately usable as drop targets.
  - When a search query or tag filter is active, hide empty non-matching groups and disable drag-and-drop so filtered views stay clean and never scramble hidden entries.

### Pointer-Based Drag & Drop (WebKitGTK / Wayland-Safe)
- Implemented in pure Vanilla TS using `pointerdown` / `pointermove` / `pointerup` / `pointercancel` (no native HTML5 `draggable` quirks on WebKitGTK/Wayland, no third-party libraries):
  - **Drag threshold:** `5px` Euclidean movement. Movements `< 5px` trigger normal click-to-select.
  - **Visual feedback:**
    - Dragged row gets subtle muted opacity (`.is-dragging`); document body uses `grabbing` cursor.
    - Hovering an entry row displays a crisp `2px` `--accent` horizontal insertion indicator line on its top or bottom edge depending on pointer Y relative to the row midpoint.
    - Hovering a group header or empty group drop zone highlights that group section (`.is-drop-target`) with `--accent-soft` / `--accent` hairline border.
  - **Drop calculation, abort & optimistic persistence:**
    - Cleanly abort and reset all drag visual state (insertion line, `.is-dragging`, `.is-drop-target`, `grabbing` cursor) on `pointercancel`, `Escape`, or vault lock so drop indicators never get stuck.
    - Builds the exact new global `ordered_ids` permutation (preserving relative order of all non-moved entries) and `target_group: string | null`.
    - Optimistically updates `entries` (and `selectedDetail.group` if the moved entry is open) and re-renders immediately.
    - Persists via `reorder_entries(orderedIds, movedId, targetGroup)`. On IPC failure, rolls back to the prior `entries` snapshot and displays an error toast.
- **Keyboard Navigation:** `ArrowUp` / `ArrowDown` navigates entries in their visible grouped sidebar order (skipping collapsed groups).

### Entry Editor & Detail View Integration
- **New / Edit Entry Form:**
  - Add a **Group** `<select>` field (`Other (Ungrouped)` + all custom groups + `+ New group…` option that reveals a compact inline text input to create/assign a new group seamlessly).
- **Entry Detail Header:**
  - Show a subtle group badge (`folder` icon + group name or `"Other"`) alongside the entry title/tags.

### Security & XSS Invariants
- Zero `innerHTML` anywhere in `src/` — all group names and entry fields rendered exclusively via `textContent` / `.value`.
- `wipeAndDestroy()` clears `groups`, `collapsedGroups`, active drag state, and all DOM inputs on lock.

---

## 4. Test & Verification Plan

### New Rust Unit Tests (`src-tauri/src/state.rs` & `src-tauri/src/vault.rs`)
1. **`custom_groups_crud_and_other_fallback`**:
   - Creates custom groups (`"Google"`, `"Work"`), rejects empty, `"Other"` / `"other"`, and case-insensitive duplicates.
   - Assigns entries to `"Google"`, renames `"Google"` -> `"Google Personal"` and verifies both `Vault.groups` and `entry.group` update and persist across `lock`/`unlock`.
   - Deletes `"Google Personal"` and verifies entries move safely to `group: None` (`Other`) with zero data loss.
2. **`reorder_entries_persists_order_and_group_move`**:
   - Reorders entries within and across groups (including moving an entry back to `Other` via `target_group: None`), verifies exact order and group persist across `lock` + `unlock`.
   - Rejects invalid permutations (duplicate IDs, missing IDs, unknown IDs) with `VaultError::InvalidInput(_)`.
3. **`backward_compatible_vault_deserialization`**:
   - Deserializes a v1 JSON vault payload omitting both `groups` on `Vault` and `group` on `VaultEntry`, confirming `vault.groups.is_empty()` and `entry.group.is_none()`.

### Verification Commands (Phase 2)
- `npx tsc --noEmit`
- `npm run build`
- `cargo check --manifest-path src-tauri/Cargo.toml`
- `cargo test --manifest-path src-tauri/Cargo.toml` (all 23 existing tests + 3 new `m4` tests = 26 tests)
