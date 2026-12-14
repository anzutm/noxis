use std::io::{self, Write};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter};
use zeroize::Zeroizing;

use crate::error::VaultError;
use crate::state::constant_time_eq;

/// Default auto-clear delay in seconds for sensitive clipboard copies. `0` disables auto-clear.
pub const DEFAULT_CLIPBOARD_CLEAR_SECS: u64 = 20;

/// Tauri event name emitted whenever Noxis clears the clipboard.
pub const CLIPBOARD_CLEARED_EVENT: &str = "clipboard-cleared";

/// Payload emitted alongside [`CLIPBOARD_CLEARED_EVENT`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ClipboardClearedPayload {
    pub reason: &'static str,
}

/// Result returned by `copy_to_clipboard`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CopyClipboardResult {
    pub cleared_in_secs: Option<u64>,
}

/// Abstraction over Wayland clipboard CLI operations to allow deterministic unit testing.
pub(crate) trait ClipboardBackend: Send + Sync + 'static {
    fn copy(&self, data: &[u8], sensitive: bool) -> Result<(), VaultError>;
    fn paste(&self) -> Result<Option<Zeroizing<Vec<u8>>>, VaultError>;
    fn clear(&self) -> Result<(), VaultError>;
}

/// Production Wayland clipboard backend backed by `wl-copy` and `wl-paste`.
///
/// Security invariant: clipboard contents are piped exclusively via `stdin`/`stdout`,
/// never passed as command-line arguments.
pub(crate) struct WaylandClipboardBackend;

impl ClipboardBackend for WaylandClipboardBackend {
    fn copy(&self, data: &[u8], sensitive: bool) -> Result<(), VaultError> {
        let mut cmd = Command::new("wl-copy");
        if sensitive {
            cmd.arg("--sensitive");
        }
        // Redirect stdout/stderr to null so wl-copy's background fork never holds pipes open.
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|err| {
                if err.kind() == io::ErrorKind::NotFound {
                    VaultError::ClipboardError("wl-copy not found in PATH".to_string())
                } else {
                    VaultError::ClipboardError("failed to start wl-copy".to_string())
                }
            })?;

        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(data)
                .map_err(|_| VaultError::ClipboardError("failed to write to wl-copy".to_string()))?;
            // Drop stdin explicitly to close the pipe and signal EOF.
        }

        let status = child
            .wait()
            .map_err(|_| VaultError::ClipboardError("failed waiting for wl-copy".to_string()))?;
        if !status.success() {
            return Err(VaultError::ClipboardError(
                "wl-copy exited with an error".to_string(),
            ));
        }

        Ok(())
    }

    fn paste(&self) -> Result<Option<Zeroizing<Vec<u8>>>, VaultError> {
        let output = Command::new("wl-paste")
            .arg("--no-newline")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .output()
            .map_err(|err| {
                if err.kind() == io::ErrorKind::NotFound {
                    VaultError::ClipboardError("wl-paste not found in PATH".to_string())
                } else {
                    VaultError::ClipboardError("failed to start wl-paste".to_string())
                }
            })?;

        if !output.status.success() {
            // wl-paste exits non-zero when the clipboard is empty or holds non-text data.
            return Ok(None);
        }

        Ok(Some(Zeroizing::new(output.stdout)))
    }

    fn clear(&self) -> Result<(), VaultError> {
        let status = Command::new("wl-copy")
            .arg("--clear")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|err| {
                if err.kind() == io::ErrorKind::NotFound {
                    VaultError::ClipboardError("wl-copy not found in PATH".to_string())
                } else {
                    VaultError::ClipboardError("failed to clear clipboard".to_string())
                }
            })?;

        if !status.success() {
            return Err(VaultError::ClipboardError(
                "wl-copy --clear exited with an error".to_string(),
            ));
        }

        Ok(())
    }
}

struct ClipboardInner {
    last_secret: Option<Zeroizing<Vec<u8>>>,
    copy_gen: u64,
    clear_after_secs: u64,
}

struct ClipboardStateInner {
    backend: Arc<dyn ClipboardBackend>,
    inner: Mutex<ClipboardInner>,
}

/// Thread-safe, cheaply cloneable clipboard manager managed by Tauri.
#[derive(Clone)]
pub struct ClipboardState {
    shared: Arc<ClipboardStateInner>,
}

impl ClipboardState {
    /// Create a production [`ClipboardState`] backed by Wayland `wl-copy`/`wl-paste`.
    pub fn new() -> Self {
        Self::with_clear_secs(DEFAULT_CLIPBOARD_CLEAR_SECS)
    }

    /// Create a production [`ClipboardState`] with an explicit initial auto-clear delay.
    pub fn with_clear_secs(clear_after_secs: u64) -> Self {
        let state = Self::with_backend(Arc::new(WaylandClipboardBackend));
        state.set_clear_after_secs(clear_after_secs);
        state
    }

    pub(crate) fn with_backend(backend: Arc<dyn ClipboardBackend>) -> Self {
        Self {
            shared: Arc::new(ClipboardStateInner {
                backend,
                inner: Mutex::new(ClipboardInner {
                    last_secret: None,
                    copy_gen: 0,
                    clear_after_secs: DEFAULT_CLIPBOARD_CLEAR_SECS,
                }),
            }),
        }
    }

    fn lock_inner(&self) -> MutexGuard<'_, ClipboardInner> {
        self.shared.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Return the configured clipboard auto-clear delay in seconds (`0` = disabled).
    pub fn clear_after_secs(&self) -> u64 {
        self.lock_inner().clear_after_secs
    }

    /// Update the clipboard auto-clear delay in seconds (`0` disables auto-clear).
    pub fn set_clear_after_secs(&self, seconds: u64) {
        self.lock_inner().clear_after_secs = seconds;
    }

    /// Copy `text` to the clipboard via the configured backend.
    ///
    /// - When `sensitive == true`, tracks a zeroizing copy in RAM and schedules an
    ///   auto-clear timer if `clear_after_secs > 0` and an [`AppHandle`] is provided.
    /// - When `sensitive == false`, increments `copy_gen` and clears any previously
    ///   tracked `last_secret` so no stale secret lingers in RAM.
    pub fn copy_sync(
        &self,
        text: Zeroizing<String>,
        sensitive: bool,
        app: Option<AppHandle>,
    ) -> Result<CopyClipboardResult, VaultError> {
        self.shared.backend.copy(text.as_bytes(), sensitive)?;

        let (expected_gen, clear_secs) = {
            let mut inner = self.lock_inner();
            inner.copy_gen = inner.copy_gen.wrapping_add(1);
            if sensitive {
                inner.last_secret = Some(Zeroizing::new(text.as_bytes().to_vec()));
            } else {
                inner.last_secret = None;
            }
            (inner.copy_gen, inner.clear_after_secs)
        };

        if sensitive && clear_secs > 0 {
            if let Some(app_handle) = app {
                let state = self.clone();
                let _ = std::thread::Builder::new()
                    .name("noxis-clipboard-clear".to_string())
                    .spawn(move || {
                        std::thread::sleep(Duration::from_secs(clear_secs));
                        let _ = state.smart_clear_sync(
                            Some(expected_gen),
                            "timeout",
                            Some(&app_handle),
                        );
                    });
            }
            return Ok(CopyClipboardResult {
                cleared_in_secs: Some(clear_secs),
            });
        }

        Ok(CopyClipboardResult {
            cleared_in_secs: None,
        })
    }

    /// Smart-clear the clipboard synchronously.
    ///
    /// Reads the current clipboard and clears it **only** if it still matches `last_secret`
    /// in constant time. Always zeroizes `last_secret` when proceeding.
    pub fn smart_clear_sync(
        &self,
        expected_gen: Option<u64>,
        reason: &'static str,
        app: Option<&AppHandle>,
    ) -> Result<bool, VaultError> {
        let expected_secret = {
            let mut inner = self.lock_inner();
            if let Some(target_gen) = expected_gen
                && inner.copy_gen != target_gen
            {
                return Ok(false);
            }
            let Some(secret) = inner.last_secret.take() else {
                return Ok(false);
            };
            inner.copy_gen = inner.copy_gen.wrapping_add(1);
            secret
        };

        let current = self.shared.backend.paste()?;
        let matches = match current {
            Some(ref bytes) => constant_time_eq(bytes.as_slice(), expected_secret.as_slice()),
            None => false,
        };

        if matches {
            self.shared.backend.clear()?;
            if let Some(app_handle) = app {
                let _ = app_handle.emit(
                    CLIPBOARD_CLEARED_EVENT,
                    ClipboardClearedPayload { reason },
                );
            }
            return Ok(true);
        }

        Ok(false)
    }

    /// Offload a smart-clear onto Tauri's blocking thread pool so UI/lock paths never stall.
    pub fn smart_clear_async(&self, reason: &'static str, app: AppHandle) {
        let state = self.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let _ = state.smart_clear_sync(None, reason, Some(&app));
        });
    }
}

impl Default for ClipboardState {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockClipboardBackend {
        content: Mutex<Option<Vec<u8>>>,
        clear_calls: Mutex<usize>,
    }

    impl MockClipboardBackend {
        fn new() -> Self {
            Self {
                content: Mutex::new(None),
                clear_calls: Mutex::new(0),
            }
        }

        fn set_external(&self, data: &[u8]) {
            *self.content.lock().unwrap() = Some(data.to_vec());
        }

        fn get_content(&self) -> Option<Vec<u8>> {
            self.content.lock().unwrap().clone()
        }

        fn clear_count(&self) -> usize {
            *self.clear_calls.lock().unwrap()
        }
    }

    impl ClipboardBackend for MockClipboardBackend {
        fn copy(&self, data: &[u8], _sensitive: bool) -> Result<(), VaultError> {
            *self.content.lock().unwrap() = Some(data.to_vec());
            Ok(())
        }

        fn paste(&self) -> Result<Option<Zeroizing<Vec<u8>>>, VaultError> {
            Ok(self.content.lock().unwrap().clone().map(Zeroizing::new))
        }

        fn clear(&self) -> Result<(), VaultError> {
            *self.content.lock().unwrap() = None;
            *self.clear_calls.lock().unwrap() += 1;
            Ok(())
        }
    }

    #[test]
    fn smart_clear_wipes_matching_secret_only() {
        let backend = Arc::new(MockClipboardBackend::new());
        let state = ClipboardState::with_backend(backend.clone());

        let res = state
            .copy_sync(Zeroizing::new("s3cr3t-pw".to_string()), true, None)
            .expect("copy should succeed");
        assert_eq!(res.cleared_in_secs, Some(DEFAULT_CLIPBOARD_CLEAR_SECS));

        // Matching clipboard is cleared.
        let cleared = state
            .smart_clear_sync(None, "timeout", None)
            .expect("smart clear should succeed");
        assert!(cleared);
        assert_eq!(backend.get_content(), None);
        assert_eq!(backend.clear_count(), 1);

        // Copy again, then simulate user copying external text.
        state
            .copy_sync(Zeroizing::new("secret-two".to_string()), true, None)
            .expect("second copy should succeed");
        backend.set_external(b"user-copied-note");

        let cleared_mismatch = state
            .smart_clear_sync(None, "timeout", None)
            .expect("smart clear on mismatch should succeed");
        assert!(!cleared_mismatch);
        assert_eq!(backend.get_content(), Some(b"user-copied-note".to_vec()));
        assert_eq!(backend.clear_count(), 1);
        assert!(state.lock_inner().last_secret.is_none());
    }

    #[test]
    fn generation_cancellation_prevents_stale_clear() {
        let backend = Arc::new(MockClipboardBackend::new());
        let state = ClipboardState::with_backend(backend.clone());

        state
            .copy_sync(Zeroizing::new("secret-A".to_string()), true, None)
            .expect("copy A should succeed");
        let gen_a = state.lock_inner().copy_gen;

        state
            .copy_sync(Zeroizing::new("secret-B".to_string()), true, None)
            .expect("copy B should succeed");
        let gen_b = state.lock_inner().copy_gen;
        assert_ne!(gen_a, gen_b);

        // Stale timer for A must be ignored.
        let cleared_a = state
            .smart_clear_sync(Some(gen_a), "timeout", None)
            .expect("stale clear should succeed as no-op");
        assert!(!cleared_a);
        assert_eq!(backend.get_content(), Some(b"secret-B".to_vec()));

        // Active timer for B clears cleanly.
        let cleared_b = state
            .smart_clear_sync(Some(gen_b), "timeout", None)
            .expect("active clear should succeed");
        assert!(cleared_b);
        assert_eq!(backend.get_content(), None);
    }

    #[test]
    fn non_sensitive_copy_clears_tracked_secret_and_disables_timer() {
        let backend = Arc::new(MockClipboardBackend::new());
        let state = ClipboardState::with_backend(backend.clone());

        state
            .copy_sync(Zeroizing::new("secret-pw".to_string()), true, None)
            .expect("sensitive copy should succeed");
        let gen_secret = state.lock_inner().copy_gen;
        assert!(state.lock_inner().last_secret.is_some());

        let res = state
            .copy_sync(Zeroizing::new("alice@example.com".to_string()), false, None)
            .expect("non-sensitive copy should succeed");
        assert_eq!(res.cleared_in_secs, None);
        assert_ne!(state.lock_inner().copy_gen, gen_secret);
        assert!(state.lock_inner().last_secret.is_none());
        assert_eq!(backend.get_content(), Some(b"alice@example.com".to_vec()));
    }

    #[test]
    fn lock_clear_wipes_active_secret_and_zeroizes() {
        let backend = Arc::new(MockClipboardBackend::new());
        let state = ClipboardState::with_backend(backend.clone());

        state
            .copy_sync(Zeroizing::new("vault-secret".to_string()), true, None)
            .expect("copy should succeed");

        let cleared = state
            .smart_clear_sync(None, "vault_locked", None)
            .expect("lock clear should succeed");
        assert!(cleared);
        assert_eq!(backend.get_content(), None);
        assert!(state.lock_inner().last_secret.is_none());
    }

    #[test]
    fn timeout_zero_disables_scheduled_clear() {
        let backend = Arc::new(MockClipboardBackend::new());
        let state = ClipboardState::with_backend(backend);

        state.set_clear_after_secs(0);
        assert_eq!(state.clear_after_secs(), 0);

        let res = state
            .copy_sync(Zeroizing::new("no-timer-secret".to_string()), true, None)
            .expect("copy should succeed");
        assert_eq!(res.cleared_in_secs, None);
    }
}
