# Noxis

Local-first, encrypted desktop password manager for Linux (Wayland / Hyprland), built with Rust, Tauri v2, and TypeScript.

![Noxis Preview](img/preview.png)

## Security Architecture

- **Binary Vault Format (`NOXS v1`):**
  - 4-byte magic (`NOXS`), 1-byte version (`1`), 1-byte flags (`0`), 16-byte CSPRNG Argon2id salt, 12-byte CSPRNG AES-GCM nonce, followed by AEAD ciphertext + 16-byte authentication tag.
  - The 34-byte header is authenticated as AES-256-GCM Additional Authenticated Data (AAD) to prevent header tampering or downgrade attacks.
- **Key Derivation & Encryption:**
  - **Argon2id** (`64 MiB` memory, `t = 3` iterations, `p = 1` lane, 32-byte key).
  - **AES-256-GCM** with fresh CSPRNG nonce per save.
- **Memory Hygiene:**
  - Derived keys, master passwords, and sensitive IPC/vault structs implement `Zeroize` / `ZeroizeOnDrop` and are wiped immediately on lock, idle auto-lock, window close (when close-to-tray is disabled), or tray quit.
  - `Debug` implementations redact secrets; frontend inputs disable autocomplete/spellcheck/autocorrect and clear DOM values on lock.
- **Atomic Disk I/O:**
  - Both `vault.enc` and `config.json` are written to a unique same-directory `.tmp` file (`O_EXCL`, mode `0o600`), flushed with `sync_all()`, and atomically renamed into place. Newly created parent directories are restricted to `0o700`.
- **Wayland Clipboard Protection:**
  - Sensitive copies pipe via `wl-copy --sensitive` over `stdin` (never via command-line arguments).
  - Smart auto-clear reads `wl-paste --no-newline`, compares in constant time against the last copied secret, and only clears if the clipboard still holds that secret.

## Features

- **Dual Theme:** Matte Neutral Graphite Dark & Light modes.
- **Custom Groups & Drag-and-Drop:** Create, rename, and delete custom groups; reorder entries and move them across groups with pointer-based drag-and-drop.
- **CSPRNG Password Generator:** Configurable length, character sets, and ambiguous-character exclusion.
- **System Tray (StatusNotifierItem):** Show/Hide toggle, one-click Lock Vault, dynamic lock status tooltip, and optional Close-to-Tray.
- **Persistent Non-Sensitive Preferences:** Auto-lock timeout, clipboard auto-clear delay, and close-to-tray preference stored in `config.json` (never secrets).

## Storage Paths (XDG)

- **Encrypted Vault:** `$XDG_DATA_HOME/noxis/vault.enc` (fallback: `$HOME/.local/share/noxis/vault.enc`)
- **Non-Sensitive Config:** `$XDG_CONFIG_HOME/noxis/config.json` (fallback: `$HOME/.config/noxis/config.json`)

## Hyprland Integration

To float and center Noxis cleanly on Hyprland:

```ini
windowrule = float, class:^(noxis)$
windowrule = size 980 660, class:^(noxis)$
windowrule = center, class:^(noxis)$
```

You can verify the active window's `class` and `title` at runtime by launching Noxis and running:

```bash
hyprctl clients | grep -A 5 -i noxis
```

## Development & Release Builds

### Prerequisites (Arch / CachyOS)

```bash
sudo pacman -S webkit2gtk-4.1 gtk3 wl-clipboard rust cargo nodejs npm
```

### Development

```bash
npm ci
npm run tauri dev
```

### Production Release Binary

Use Tauri's CLI so the production frontend (`dist/`) is built and embedded via `custom-protocol` (instead of `devUrl`):

```bash
npx tauri build --no-bundle
```

*(Or, if invoking Cargo directly after `npm run build`, pass `--features tauri/custom-protocol`.)*

The stripped release binary is written to `src-tauri/target/release/noxis`.

### Arch / CachyOS Packaging

A ready-to-use `PKGBUILD` and `.desktop` entry are provided in `packaging/linux/`:

```bash
cd packaging/linux && makepkg -si
```

## License

MIT — see [LICENSE](LICENSE).
