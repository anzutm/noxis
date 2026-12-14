use std::ffi::OsStr;
use std::fmt;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};

use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::crypto;
use crate::error::VaultError;

/// Current JSON vault schema version.
pub const VAULT_SCHEMA_VERSION: u32 = 1;

/// A single credential entry stored inside a [`Vault`].
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultEntry {
    pub id: String,
    pub title: String,
    pub username: String,
    pub password: String,
    pub url: Option<String>,
    pub notes: Option<String>,
    pub tags: Vec<String>,
    #[serde(default)]
    pub group: Option<String>,
    pub created_at: u64,
    pub updated_at: u64,
}

impl fmt::Debug for VaultEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VaultEntry")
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

impl Zeroize for VaultEntry {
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

impl Drop for VaultEntry {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for VaultEntry {}

impl VaultEntry {
    /// Construct a new [`VaultEntry`] with a CSPRNG hex ID and current Unix timestamps.
    pub fn new(
        title: String,
        username: String,
        password: String,
        url: Option<String>,
        notes: Option<String>,
        tags: Vec<String>,
    ) -> Result<Self, VaultError> {
        let now = current_unix_timestamp();
        Ok(Self {
            id: generate_entry_id()?,
            title,
            username,
            password,
            url,
            notes,
            tags,
            group: None,
            created_at: now,
            updated_at: now,
        })
    }
}

/// Top-level decrypted vault container.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Vault {
    pub version: u32,
    pub created_at: u64,
    pub updated_at: u64,
    #[serde(default)]
    pub groups: Vec<String>,
    pub entries: Vec<VaultEntry>,
}

impl fmt::Debug for Vault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Vault")
            .field("version", &self.version)
            .field("created_at", &self.created_at)
            .field("updated_at", &self.updated_at)
            .field("groups", &self.groups)
            .field("entries", &self.entries)
            .finish()
    }
}

impl Zeroize for Vault {
    fn zeroize(&mut self) {
        self.version.zeroize();
        self.created_at.zeroize();
        self.updated_at.zeroize();
        self.groups.zeroize();
        self.entries.zeroize();
    }
}

impl Drop for Vault {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for Vault {}

impl Vault {
    /// Create a new empty [`Vault`] initialized with the current schema version and timestamp.
    pub fn new() -> Self {
        let now = current_unix_timestamp();
        Self {
            version: VAULT_SCHEMA_VERSION,
            created_at: now,
            updated_at: now,
            groups: Vec::new(),
            entries: Vec::new(),
        }
    }
}

impl Default for Vault {
    fn default() -> Self {
        Self::new()
    }
}

/// Return the current Unix timestamp in seconds.
pub fn current_unix_timestamp() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// Generate a 128-bit CSPRNG identifier encoded as 32 lowercase hex characters.
pub fn generate_entry_id() -> Result<String, VaultError> {
    let bytes: [u8; 16] = crypto::fill_random()?;
    Ok(encode_hex_lower(&bytes))
}

fn encode_hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

/// Resolve the default encrypted vault path on Linux:
/// `$XDG_DATA_HOME/noxis/vault.enc`, falling back to `$HOME/.local/share/noxis/vault.enc`.
pub fn default_vault_path() -> Result<PathBuf, VaultError> {
    let xdg = std::env::var_os("XDG_DATA_HOME");
    let home = std::env::var_os("HOME");
    resolve_vault_path(xdg.as_deref(), home.as_deref())
}

fn resolve_vault_path(
    xdg_data_home: Option<&OsStr>,
    home: Option<&OsStr>,
) -> Result<PathBuf, VaultError> {
    if let Some(xdg) = xdg_data_home
        && !xdg.is_empty()
    {
        return Ok(PathBuf::from(xdg).join("noxis").join("vault.enc"));
    }

    if let Some(home) = home
        && !home.is_empty()
    {
        return Ok(PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("noxis")
            .join("vault.enc"));
    }

    Err(VaultError::IoError(io::Error::new(
        io::ErrorKind::NotFound,
        "neither XDG_DATA_HOME nor HOME is set",
    )))
}

/// Atomically serialize, encrypt, and save `vault` to `path`.
///
/// - If the parent directory does not already exist, creates it and sets mode `0o700` on Unix.
///   Pre-existing parent directories keep their existing permissions untouched.
/// - Writes ciphertext to a unique same-directory `.tmp` file opened with `O_EXCL` and mode `0o600`,
///   flushes via `sync_all()`, and atomically renames it over `path`.
/// - Cleans up the `.tmp` file if any step fails after creation.
pub fn save_vault(path: &Path, vault: &Vault, master_password: &[u8]) -> Result<(), VaultError> {
    let file_name = path.file_name().ok_or_else(|| {
        VaultError::IoError(io::Error::new(
            io::ErrorKind::InvalidInput,
            "vault path must include a file name",
        ))
    })?;

    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };

    let plaintext = Zeroizing::new(serde_json::to_vec(vault)?);
    let encrypted = crypto::encrypt(&plaintext, master_password)?;

    let parent_existed = parent.exists();
    if !parent_existed {
        let mut dir_builder = DirBuilder::new();
        dir_builder.recursive(true);
        #[cfg(unix)]
        dir_builder.mode(0o700);
        dir_builder.create(parent)?;

        #[cfg(unix)]
        fs::set_permissions(parent, fs::Permissions::from_mode(0o700))?;
    }

    let suffix_bytes: [u8; 8] = crypto::fill_random()?;
    let tmp_name = format!(
        ".{}.{}.tmp",
        file_name.to_string_lossy(),
        encode_hex_lower(&suffix_bytes)
    );
    let tmp_path = parent.join(tmp_name);

    let mut open_options = OpenOptions::new();
    open_options.write(true).create_new(true);
    #[cfg(unix)]
    open_options.mode(0o600);

    let mut tmp_file = open_options.open(&tmp_path)?;

    let write_and_rename = (|| -> Result<(), VaultError> {
        #[cfg(unix)]
        tmp_file.set_permissions(fs::Permissions::from_mode(0o600))?;

        tmp_file.write_all(&encrypted)?;
        tmp_file.sync_all()?;
        drop(tmp_file);

        fs::rename(&tmp_path, path)?;

        // Best-effort fsync of the parent directory to persist the rename entry.
        if let Ok(dir) = File::open(parent) {
            let _ = dir.sync_all();
        }

        Ok(())
    })();

    if let Err(err) = write_and_rename {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    Ok(())
}

/// Read, decrypt, and deserialize a [`Vault`] from `path`.
pub fn load_vault(path: &Path, master_password: &[u8]) -> Result<Vault, VaultError> {
    let data = fs::read(path).map_err(|err| {
        if err.kind() == io::ErrorKind::NotFound {
            VaultError::VaultNotFound
        } else {
            VaultError::IoError(err)
        }
    })?;

    let plaintext = crypto::decrypt(&data, master_password)?;
    let vault: Vault = serde_json::from_slice(&plaintext)?;
    Ok(vault)
}

/// Create and persist a brand-new empty vault at `path`, failing if one already exists.
pub fn create_vault(path: &Path, master_password: &[u8]) -> Result<Vault, VaultError> {
    if path.exists() {
        return Err(VaultError::VaultAlreadyExists);
    }

    let vault = Vault::new();
    save_vault(path, &vault, master_password)?;
    Ok(vault)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDirGuard {
        path: PathBuf,
    }

    impl TempDirGuard {
        fn new(label: &str) -> Self {
            let suffix: [u8; 8] = crypto::fill_random().expect("CSPRNG should work");
            let path = std::env::temp_dir().join(format!(
                "noxis-test-{}-{}",
                label,
                encode_hex_lower(&suffix)
            ));
            fs::create_dir_all(&path).expect("should create temp test directory");
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn count_tmp_files(dir: &Path) -> usize {
        fs::read_dir(dir)
            .expect("should read directory")
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .count()
    }

    #[test]
    fn save_and_load_vault_roundtrip_permissions_and_no_tmp() {
        let root = TempDirGuard::new("roundtrip");
        let new_parent = root.path().join("nested-vault-dir");
        let vault_path = new_parent.join("vault.enc");
        let password = b"vault-master-password!";

        let mut vault = Vault::new();
        let entry1 = VaultEntry::new(
            "GitHub".to_string(),
            "octocat".to_string(),
            "s3cr3t-gh-pass".to_string(),
            Some("https://github.com".to_string()),
            Some("2FA backup codes stored offline".to_string()),
            vec!["work".to_string(), "dev".to_string()],
        )
        .expect("entry1 creation should succeed");
        let entry2 = VaultEntry::new(
            "Local Server".to_string(),
            "admin".to_string(),
            "another-secret".to_string(),
            None,
            None,
            vec![],
        )
        .expect("entry2 creation should succeed");

        assert_eq!(entry1.id.len(), 32);
        assert_ne!(entry1.id, entry2.id);

        vault.entries.push(entry1);
        vault.entries.push(entry2);

        save_vault(&vault_path, &vault, password).expect("save_vault should succeed");

        #[cfg(unix)]
        {
            let dir_mode = fs::metadata(&new_parent)
                .expect("parent metadata")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(dir_mode, 0o700, "newly created parent dir must be 0o700");

            let file_mode = fs::metadata(&vault_path)
                .expect("vault metadata")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(file_mode, 0o600, "vault file must be 0o600");
        }

        assert_eq!(
            count_tmp_files(&new_parent),
            0,
            "no .tmp files may remain after save_vault"
        );

        let loaded = load_vault(&vault_path, password).expect("load_vault should succeed");
        assert_eq!(loaded, vault);

        assert!(matches!(
            load_vault(&vault_path, b"wrong-pass"),
            Err(VaultError::WrongPasswordOrCorrupted)
        ));

        // Saving a second time overwrites atomically and preserves 0o600 without .tmp leftovers.
        let mut updated = vault.clone();
        updated.updated_at += 10;
        updated.entries.pop();
        save_vault(&vault_path, &updated, password).expect("second save_vault should succeed");

        #[cfg(unix)]
        {
            let file_mode = fs::metadata(&vault_path)
                .expect("vault metadata")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(file_mode, 0o600);
        }
        assert_eq!(count_tmp_files(&new_parent), 0);

        let reloaded = load_vault(&vault_path, password).expect("reload should succeed");
        assert_eq!(reloaded, updated);
    }

    #[test]
    fn save_vault_preserves_preexisting_parent_dir_permissions() {
        let root = TempDirGuard::new("preexisting-parent");
        let existing_dir = root.path().join("shared-dir");
        fs::create_dir(&existing_dir).expect("should create existing dir");

        #[cfg(unix)]
        fs::set_permissions(&existing_dir, fs::Permissions::from_mode(0o755))
            .expect("should set 0o755");

        let vault_path = existing_dir.join("vault.enc");
        let vault = Vault::new();
        save_vault(&vault_path, &vault, b"pw").expect("save_vault should succeed");

        #[cfg(unix)]
        {
            let dir_mode = fs::metadata(&existing_dir)
                .expect("dir metadata")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(
                dir_mode, 0o755,
                "pre-existing parent directory permissions must not be mutated"
            );

            let file_mode = fs::metadata(&vault_path)
                .expect("file metadata")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(file_mode, 0o600);
        }
        assert_eq!(count_tmp_files(&existing_dir), 0);
    }

    #[test]
    fn load_missing_vault_and_create_existing_vault() {
        let root = TempDirGuard::new("missing-existing");
        let vault_path = root.path().join("vault.enc");

        assert!(matches!(
            load_vault(&vault_path, b"pw"),
            Err(VaultError::VaultNotFound)
        ));

        let created = create_vault(&vault_path, b"pw").expect("create_vault should succeed");
        assert_eq!(created.version, VAULT_SCHEMA_VERSION);
        assert!(created.entries.is_empty());

        assert!(matches!(
            create_vault(&vault_path, b"pw"),
            Err(VaultError::VaultAlreadyExists)
        ));
    }

    #[test]
    fn save_vault_cleans_up_tmp_on_rename_failure() {
        let root = TempDirGuard::new("rename-fail");
        // Creating a directory at the target vault path causes fs::rename(file, dir) to fail.
        let target_is_dir = root.path().join("vault.enc");
        fs::create_dir(&target_is_dir).expect("should create target directory");

        let vault = Vault::new();
        let err = save_vault(&target_is_dir, &vault, b"pw")
            .expect_err("saving over a directory must fail");
        assert!(matches!(err, VaultError::IoError(_)));
        assert_eq!(
            count_tmp_files(root.path()),
            0,
            "temp file must be removed when rename fails"
        );
    }

    #[test]
    fn default_vault_path_resolution() {
        let with_xdg = resolve_vault_path(
            Some(OsStr::new("/custom/xdg")),
            Some(OsStr::new("/home/alice")),
        )
        .expect("should resolve XDG_DATA_HOME");
        assert_eq!(with_xdg, PathBuf::from("/custom/xdg/noxis/vault.enc"));

        let fallback_home = resolve_vault_path(None, Some(OsStr::new("/home/alice")))
            .expect("should fall back to HOME");
        assert_eq!(
            fallback_home,
            PathBuf::from("/home/alice/.local/share/noxis/vault.enc")
        );

        let empty_xdg = resolve_vault_path(Some(OsStr::new("")), Some(OsStr::new("/home/alice")))
            .expect("empty XDG_DATA_HOME should fall back to HOME");
        assert_eq!(
            empty_xdg,
            PathBuf::from("/home/alice/.local/share/noxis/vault.enc")
        );

        assert!(matches!(
            resolve_vault_path(None, None),
            Err(VaultError::IoError(_))
        ));
    }

    #[test]
    fn zeroize_and_redacted_debug() {
        let mut entry = VaultEntry::new(
            "Bank".to_string(),
            "alice".to_string(),
            "super-secret-password-999".to_string(),
            Some("https://bank.example".to_string()),
            Some("secret-pin-4321".to_string()),
            vec!["finance".to_string()],
        )
        .expect("entry should build");

        let debug_str = format!("{entry:?}");
        assert!(!debug_str.contains("super-secret-password-999"));
        assert!(!debug_str.contains("secret-pin-4321"));
        assert!(debug_str.contains("[REDACTED]"));

        entry.zeroize();
        assert!(entry.id.is_empty());
        assert!(entry.title.is_empty());
        assert!(entry.username.is_empty());
        assert!(entry.password.is_empty());
        assert!(entry.url.is_none());
        assert!(entry.notes.is_none());
        assert!(entry.tags.is_empty());
        assert_eq!(entry.created_at, 0);
        assert_eq!(entry.updated_at, 0);

        let mut vault = Vault::new();
        vault.entries.push(
            VaultEntry::new(
                "Email".to_string(),
                "bob".to_string(),
                "mail-secret".to_string(),
                None,
                None,
                vec![],
            )
            .expect("entry should build"),
        );
        vault.zeroize();
        assert_eq!(vault.version, 0);
        assert_eq!(vault.created_at, 0);
        assert_eq!(vault.updated_at, 0);
        assert!(vault.groups.is_empty());
        assert!(vault.entries.is_empty());
    }

    #[test]
    fn backward_compatible_vault_deserialization() {
        let legacy_json = r#"{
            "version": 1,
            "created_at": 1700000000,
            "updated_at": 1700000001,
            "entries": [
                {
                    "id": "0123456789abcdef0123456789abcdef",
                    "title": "Legacy Account",
                    "username": "alice",
                    "password": "secret",
                    "url": null,
                    "notes": null,
                    "tags": ["work"],
                    "created_at": 1700000000,
                    "updated_at": 1700000001
                }
            ]
        }"#;

        let vault: Vault =
            serde_json::from_str(legacy_json).expect("legacy v1 vault JSON must deserialize");
        assert!(vault.groups.is_empty());
        assert_eq!(vault.entries.len(), 1);
        assert_eq!(vault.entries[0].group, None);
    }
}
