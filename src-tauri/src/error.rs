use serde::{Serialize, Serializer};
use thiserror::Error;

/// Error type for vault cryptographic, format, serialization, session, and disk I/O operations.
///
/// Security invariant: `Display`, `Debug`, and `Serialize` representations never include master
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

    #[error("vault is locked")]
    VaultLocked,

    #[error("entry not found")]
    EntryNotFound,

    /// Security invariant: callers MUST only pass static/safe validation messages,
    /// never user passwords, keys, notes, or secret input values.
    #[error("invalid input: {0}")]
    InvalidInput(String),

    /// Security invariant: callers MUST only pass static/safe error descriptions,
    /// never clipboard contents or secret values.
    #[error("clipboard error: {0}")]
    ClipboardError(String),
}

impl VaultError {
    /// Stable, machine-readable error code for IPC consumers.
    pub fn error_code(&self) -> &'static str {
        match self {
            Self::InvalidFormat => "INVALID_FORMAT",
            Self::UnsupportedVersion(_) => "UNSUPPORTED_VERSION",
            Self::CryptoError => "CRYPTO_ERROR",
            Self::WrongPasswordOrCorrupted => "WRONG_PASSWORD_OR_CORRUPTED",
            Self::IoError(_) => "IO_ERROR",
            Self::SerializationError => "SERIALIZATION_ERROR",
            Self::VaultAlreadyExists => "VAULT_ALREADY_EXISTS",
            Self::VaultNotFound => "VAULT_NOT_FOUND",
            Self::VaultLocked => "VAULT_LOCKED",
            Self::EntryNotFound => "ENTRY_NOT_FOUND",
            Self::InvalidInput(_) => "INVALID_INPUT",
            Self::ClipboardError(_) => "CLIPBOARD_ERROR",
        }
    }
}

#[derive(Serialize)]
struct SerializedVaultError {
    code: &'static str,
    message: String,
}

impl Serialize for VaultError {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let payload = SerializedVaultError {
            code: self.error_code(),
            message: self.to_string(),
        };
        payload.serialize(serializer)
    }
}

impl From<serde_json::Error> for VaultError {
    fn from(_err: serde_json::Error) -> Self {
        Self::SerializationError
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vault_error_serializes_structured_code_and_message() {
        let locked = serde_json::to_value(&VaultError::VaultLocked)
            .expect("VaultError should serialize to JSON");
        assert_eq!(locked["code"], "VAULT_LOCKED");
        assert_eq!(locked["message"], "vault is locked");

        let not_found = serde_json::to_value(&VaultError::EntryNotFound)
            .expect("EntryNotFound should serialize");
        assert_eq!(not_found["code"], "ENTRY_NOT_FOUND");
        assert_eq!(not_found["message"], "entry not found");

        let invalid = serde_json::to_value(&VaultError::InvalidInput(
            "master password cannot be empty".to_string(),
        ))
        .expect("InvalidInput should serialize");
        assert_eq!(invalid["code"], "INVALID_INPUT");
        assert_eq!(
            invalid["message"],
            "invalid input: master password cannot be empty"
        );

        let unsupported = serde_json::to_value(&VaultError::UnsupportedVersion(9))
            .expect("UnsupportedVersion should serialize");
        assert_eq!(unsupported["code"], "UNSUPPORTED_VERSION");
        assert_eq!(unsupported["message"], "unsupported vault format version: 9");
    }
}
