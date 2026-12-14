use std::ffi::OsStr;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};

use serde::{Deserialize, Serialize};

use crate::clipboard::DEFAULT_CLIPBOARD_CLEAR_SECS;
use crate::crypto;
use crate::error::VaultError;
use crate::state::DEFAULT_AUTO_LOCK_SECS;

/// Non-sensitive application preferences persisted to `$XDG_CONFIG_HOME/noxis/config.json`.
///
/// Security invariant: `AppConfig` MUST NEVER store master passwords, derived keys,
/// vault entries, group names, or any secret metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub auto_lock_secs: u64,
    pub clipboard_clear_secs: u64,
    pub close_to_tray: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            auto_lock_secs: DEFAULT_AUTO_LOCK_SECS,
            clipboard_clear_secs: DEFAULT_CLIPBOARD_CLEAR_SECS,
            close_to_tray: true,
        }
    }
}

struct ConfigStoreInner {
    path: Option<PathBuf>,
    config: AppConfig,
}

/// Thread-safe serialized store for reading and atomically persisting [`AppConfig`].
pub struct ConfigStore {
    inner: Mutex<ConfigStoreInner>,
}

impl ConfigStore {
    /// Load configuration from the platform default XDG path, falling back to defaults
    /// if the path cannot be resolved or the file is missing/malformed.
    pub fn load_default() -> Self {
        let path = default_config_path().ok();
        let config = path.as_deref().map(load_config).unwrap_or_default();
        Self {
            inner: Mutex::new(ConfigStoreInner { path, config }),
        }
    }

    /// Create a [`ConfigStore`] backed by an explicit file path.
    pub fn with_path(path: PathBuf) -> Self {
        let config = load_config(&path);
        Self {
            inner: Mutex::new(ConfigStoreInner {
                path: Some(path),
                config,
            }),
        }
    }

    fn lock_inner(&self) -> MutexGuard<'_, ConfigStoreInner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Return a snapshot of the current in-memory [`AppConfig`].
    pub fn snapshot(&self) -> AppConfig {
        self.lock_inner().config.clone()
    }

    /// Apply `mutate` to a candidate config, persist it atomically disk-first, and commit
    /// to in-memory state only after disk persistence succeeds.
    pub fn update_and_save<F>(&self, mutate: F) -> Result<AppConfig, VaultError>
    where
        F: FnOnce(&mut AppConfig),
    {
        let mut inner = self.lock_inner();
        let mut candidate = inner.config.clone();
        mutate(&mut candidate);

        if let Some(ref path) = inner.path {
            save_config(path, &candidate)?;
        }

        inner.config = candidate.clone();
        Ok(candidate)
    }
}

/// Resolve the default configuration file path on Linux:
/// `$XDG_CONFIG_HOME/noxis/config.json`, falling back to `$HOME/.config/noxis/config.json`.
pub fn default_config_path() -> Result<PathBuf, VaultError> {
    let xdg = std::env::var_os("XDG_CONFIG_HOME");
    let home = std::env::var_os("HOME");
    resolve_config_path(xdg.as_deref(), home.as_deref())
}

fn resolve_config_path(
    xdg_config_home: Option<&OsStr>,
    home: Option<&OsStr>,
) -> Result<PathBuf, VaultError> {
    if let Some(xdg) = xdg_config_home
        && !xdg.is_empty()
    {
        return Ok(PathBuf::from(xdg).join("noxis").join("config.json"));
    }

    if let Some(home) = home
        && !home.is_empty()
    {
        return Ok(PathBuf::from(home)
            .join(".config")
            .join("noxis")
            .join("config.json"));
    }

    Err(VaultError::IoError(io::Error::new(
        io::ErrorKind::NotFound,
        "neither XDG_CONFIG_HOME nor HOME is set",
    )))
}

/// Load [`AppConfig`] from `path`, gracefully falling back to [`AppConfig::default`] if the
/// file is missing, unreadable, or contains malformed JSON.
pub fn load_config(path: &Path) -> AppConfig {
    let Ok(bytes) = fs::read(path) else {
        return AppConfig::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

/// Atomically serialize and save `config` to `path`.
///
/// - If the parent directory does not already exist, creates it with mode `0o700` on Unix.
///   Pre-existing parent directories keep their existing permissions untouched.
/// - Writes JSON to a unique same-directory `.tmp` file opened with `O_EXCL` and mode `0o600`,
///   flushes via `sync_all()`, and atomically renames it over `path`.
pub fn save_config(path: &Path, config: &AppConfig) -> Result<(), VaultError> {
    let file_name = path.file_name().ok_or_else(|| {
        VaultError::IoError(io::Error::new(
            io::ErrorKind::InvalidInput,
            "config path must include a file name",
        ))
    })?;

    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };

    let mut payload = serde_json::to_vec_pretty(config)?;
    payload.push(b'\n');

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

        tmp_file.write_all(&payload)?;
        tmp_file.sync_all()?;
        drop(tmp_file);

        fs::rename(&tmp_path, path)?;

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

fn encode_hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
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
                "noxis-config-test-{}-{}",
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
    fn missing_config_returns_defaults() {
        let root = TempDirGuard::new("missing");
        let cfg_path = root.path().join("nonexistent.json");
        let loaded = load_config(&cfg_path);
        assert_eq!(loaded, AppConfig::default());
        assert_eq!(loaded.auto_lock_secs, 300);
        assert_eq!(loaded.clipboard_clear_secs, 20);
        assert!(loaded.close_to_tray);
    }

    #[test]
    fn save_and_load_config_roundtrip_and_permissions() {
        let root = TempDirGuard::new("roundtrip");
        let nested_dir = root.path().join("noxis-cfg");
        let cfg_path = nested_dir.join("config.json");

        let cfg = AppConfig {
            auto_lock_secs: 900,
            clipboard_clear_secs: 60,
            close_to_tray: false,
        };

        save_config(&cfg_path, &cfg).expect("save_config should succeed");

        #[cfg(unix)]
        {
            let dir_mode = fs::metadata(&nested_dir)
                .expect("dir metadata")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(dir_mode, 0o700, "newly created parent dir must be 0o700");

            let file_mode = fs::metadata(&cfg_path)
                .expect("file metadata")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(file_mode, 0o600, "config.json must be 0o600");
        }

        assert_eq!(
            count_tmp_files(&nested_dir),
            0,
            "no .tmp files may remain after save_config"
        );

        let loaded = load_config(&cfg_path);
        assert_eq!(loaded, cfg);
    }

    #[test]
    fn corrupted_config_falls_back_to_defaults() {
        let root = TempDirGuard::new("corrupt");
        let cfg_path = root.path().join("config.json");
        fs::write(&cfg_path, b"{ not valid json !!!").expect("write corrupt config");

        let loaded = load_config(&cfg_path);
        assert_eq!(loaded, AppConfig::default());
    }

    #[test]
    fn default_config_path_resolution() {
        let with_xdg = resolve_config_path(
            Some(OsStr::new("/custom/xdg-config")),
            Some(OsStr::new("/home/alice")),
        )
        .expect("should resolve XDG_CONFIG_HOME");
        assert_eq!(with_xdg, PathBuf::from("/custom/xdg-config/noxis/config.json"));

        let fallback_home = resolve_config_path(None, Some(OsStr::new("/home/alice")))
            .expect("should fall back to HOME");
        assert_eq!(
            fallback_home,
            PathBuf::from("/home/alice/.config/noxis/config.json")
        );

        let empty_xdg =
            resolve_config_path(Some(OsStr::new("")), Some(OsStr::new("/home/alice")))
                .expect("empty XDG_CONFIG_HOME should fall back to HOME");
        assert_eq!(
            empty_xdg,
            PathBuf::from("/home/alice/.config/noxis/config.json")
        );

        assert!(matches!(
            resolve_config_path(None, None),
            Err(VaultError::IoError(_))
        ));
    }

    #[test]
    fn config_store_serializes_updates_and_preserves_state_on_error() {
        let root = TempDirGuard::new("store");
        let cfg_path = root.path().join("config.json");
        let store = ConfigStore::with_path(cfg_path.clone());

        let updated = store
            .update_and_save(|cfg| {
                cfg.auto_lock_secs = 60;
                cfg.close_to_tray = false;
            })
            .expect("first update should succeed");
        assert_eq!(updated.auto_lock_secs, 60);
        assert!(!updated.close_to_tray);
        assert_eq!(load_config(&cfg_path), updated);

        // Pointing at a directory causes save_config to fail; in-memory config must stay unchanged.
        let dir_target = root.path().join("dir-target");
        fs::create_dir(&dir_target).expect("create dir target");
        let failing_store = ConfigStore::with_path(dir_target);
        let err = failing_store
            .update_and_save(|cfg| cfg.auto_lock_secs = 1800)
            .expect_err("saving over directory must fail");
        assert!(matches!(err, VaultError::IoError(_)));
        assert_eq!(failing_store.snapshot(), AppConfig::default());
    }
}
