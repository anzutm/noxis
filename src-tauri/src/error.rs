use thiserror::Error;

/// Error type for vault cryptographic, format, serialization, and disk I/O operations.
///
/// Security invariant: `Display` and `Debug` representations never include master
/// passwords, derived keys, decrypted plaintext, or raw JSON payload fragments.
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
