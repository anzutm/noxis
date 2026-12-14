use aes_gcm::{
    Aes256Gcm, KeyInit,
    aead::{Aead, Nonce, Payload},
};
use argon2::{Algorithm, Argon2, Params, Version};
use rand::{TryRng, rngs::SysRng};
use zeroize::Zeroizing;

use crate::error::VaultError;

/// 4-byte magic identifier at the start of every Noxis binary vault file.
pub const VAULT_MAGIC: &[u8; 4] = b"NOXS";

/// Supported binary vault format version.
pub const VAULT_FORMAT_VERSION: u8 = 0x01;

/// Length of the authenticated header (`magic` + `version`) in bytes.
pub const HEADER_LEN: usize = 5;

/// Length of the Argon2id salt in bytes.
pub const SALT_LEN: usize = 16;

/// Length of the AES-256-GCM nonce in bytes (96-bit).
pub const NONCE_LEN: usize = 12;

/// Length of the AES-256-GCM authentication tag in bytes (128-bit).
pub const GCM_TAG_LEN: usize = 16;

/// Minimum valid size of a v1 binary vault file (`header + salt + nonce + tag`).
pub const MIN_VAULT_LEN: usize = HEADER_LEN + SALT_LEN + NONCE_LEN + GCM_TAG_LEN;

/// Argon2id memory cost in KiB (64 MiB).
pub const ARGON2_M_COST_KIB: u32 = 65_536;

/// Argon2id time cost (iterations).
pub const ARGON2_T_COST: u32 = 3;

/// Argon2id parallelism degree.
pub const ARGON2_P_COST: u32 = 1;

/// Derived symmetric key length in bytes (256-bit).
pub const KEY_LEN: usize = 32;

/// Fill a fixed-size byte array directly from the operating system CSPRNG.
pub(crate) fn fill_random<const N: usize>() -> Result<[u8; N], VaultError> {
    let mut buf = [0u8; N];
    SysRng
        .try_fill_bytes(&mut buf)
        .map_err(|_| VaultError::CryptoError)?;
    Ok(buf)
}

/// Derive a 256-bit encryption key from `master_password` and `salt` using Argon2id v0x13.
fn derive_key(
    master_password: &[u8],
    salt: &[u8; SALT_LEN],
) -> Result<Zeroizing<[u8; KEY_LEN]>, VaultError> {
    let params = Params::new(
        ARGON2_M_COST_KIB,
        ARGON2_T_COST,
        ARGON2_P_COST,
        Some(KEY_LEN),
    )
    .map_err(|_| VaultError::CryptoError)?;

    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut key = Zeroizing::new([0u8; KEY_LEN]);
    argon2
        .hash_password_into(master_password, salt, key.as_mut())
        .map_err(|_| VaultError::CryptoError)?;
    Ok(key)
}

/// Encrypt `plaintext` using Argon2id key derivation and AES-256-GCM.
///
/// Output layout (Binary Vault Format v1):
/// `[4-byte magic: b"NOXS"][1-byte version: 0x01][16-byte salt][12-byte nonce][ciphertext + 16-byte GCM tag]`
///
/// The 5-byte header (`magic + version`) is bound as AES-256-GCM Additional Authenticated Data (AAD).
pub fn encrypt(plaintext: &[u8], master_password: &[u8]) -> Result<Vec<u8>, VaultError> {
    let salt: [u8; SALT_LEN] = fill_random()?;
    let nonce_bytes: [u8; NONCE_LEN] = fill_random()?;
    let key = derive_key(master_password, &salt)?;

    let mut header = [0u8; HEADER_LEN];
    header[..4].copy_from_slice(VAULT_MAGIC);
    header[4] = VAULT_FORMAT_VERSION;

    let cipher = Aes256Gcm::new_from_slice(key.as_ref()).map_err(|_| VaultError::CryptoError)?;
    let nonce = Nonce::<Aes256Gcm>::from(nonce_bytes);
    let ciphertext = cipher
        .encrypt(
            &nonce,
            Payload {
                msg: plaintext,
                aad: &header,
            },
        )
        .map_err(|_| VaultError::CryptoError)?;

    let mut out = Vec::with_capacity(HEADER_LEN + SALT_LEN + NONCE_LEN + ciphertext.len());
    out.extend_from_slice(&header);
    out.extend_from_slice(&salt);
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

/// Validate and decrypt a Binary Vault Format v1 blob, returning plaintext wrapped in `Zeroizing`.
pub fn decrypt(data: &[u8], master_password: &[u8]) -> Result<Zeroizing<Vec<u8>>, VaultError> {
    if data.len() < HEADER_LEN {
        return Err(VaultError::InvalidFormat);
    }

    let header = &data[..HEADER_LEN];
    if &header[..4] != VAULT_MAGIC {
        return Err(VaultError::InvalidFormat);
    }

    let version = header[4];
    if version != VAULT_FORMAT_VERSION {
        return Err(VaultError::UnsupportedVersion(version));
    }

    if data.len() < MIN_VAULT_LEN {
        return Err(VaultError::InvalidFormat);
    }

    let salt_start = HEADER_LEN;
    let nonce_start = salt_start + SALT_LEN;
    let ciphertext_start = nonce_start + NONCE_LEN;

    let salt: [u8; SALT_LEN] = data[salt_start..nonce_start]
        .try_into()
        .map_err(|_| VaultError::InvalidFormat)?;
    let nonce_bytes: [u8; NONCE_LEN] = data[nonce_start..ciphertext_start]
        .try_into()
        .map_err(|_| VaultError::InvalidFormat)?;
    let ciphertext = &data[ciphertext_start..];

    let key = derive_key(master_password, &salt)?;
    let cipher = Aes256Gcm::new_from_slice(key.as_ref()).map_err(|_| VaultError::CryptoError)?;
    let nonce = Nonce::<Aes256Gcm>::from(nonce_bytes);

    let plaintext = cipher
        .decrypt(
            &nonce,
            Payload {
                msg: ciphertext,
                aad: header,
            },
        )
        .map_err(|_| VaultError::WrongPasswordOrCorrupted)?;

    Ok(Zeroizing::new(plaintext))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypt_decrypt_roundtrip() {
        let password = b"correct-horse-battery-staple";
        let plaintext = b"{\"vault\":\"top-secret-entries\"}";

        let encrypted_a = encrypt(plaintext, password).expect("encryption should succeed");
        let encrypted_b = encrypt(plaintext, password).expect("second encryption should succeed");

        assert_eq!(&encrypted_a[..4], VAULT_MAGIC);
        assert_eq!(encrypted_a[4], VAULT_FORMAT_VERSION);
        assert_eq!(encrypted_a.len(), MIN_VAULT_LEN + plaintext.len());
        assert_ne!(
            &encrypted_a[HEADER_LEN..HEADER_LEN + SALT_LEN],
            &encrypted_b[HEADER_LEN..HEADER_LEN + SALT_LEN],
            "each encryption must use a fresh random salt"
        );
        assert_ne!(
            &encrypted_a[HEADER_LEN + SALT_LEN..HEADER_LEN + SALT_LEN + NONCE_LEN],
            &encrypted_b[HEADER_LEN + SALT_LEN..HEADER_LEN + SALT_LEN + NONCE_LEN],
            "each encryption must use a fresh random nonce"
        );
        assert_ne!(encrypted_a, encrypted_b);

        let decrypted = decrypt(&encrypted_a, password).expect("decryption should succeed");
        assert_eq!(decrypted.as_slice(), plaintext);

        // Empty plaintext roundtrip.
        let empty_encrypted = encrypt(b"", password).expect("empty encryption should succeed");
        assert_eq!(empty_encrypted.len(), MIN_VAULT_LEN);
        let empty_decrypted =
            decrypt(&empty_encrypted, password).expect("empty decryption should succeed");
        assert!(empty_decrypted.is_empty());
    }

    #[test]
    fn wrong_master_password_fails() {
        let encrypted = encrypt(b"sensitive payload", b"right-password")
            .expect("encryption should succeed");

        let err = decrypt(&encrypted, b"wrong-password").expect_err("wrong password must fail");
        assert!(matches!(err, VaultError::WrongPasswordOrCorrupted));
    }

    #[test]
    fn tampering_header_salt_nonce_ciphertext_and_tag_fails() {
        let password = b"master-pass-123";
        let plaintext = b"authenticated vault contents";
        let encrypted = encrypt(plaintext, password).expect("encryption should succeed");

        // Tamper magic bytes -> InvalidFormat.
        let mut tampered_magic = encrypted.clone();
        tampered_magic[0] ^= 0x01;
        assert!(matches!(
            decrypt(&tampered_magic, password),
            Err(VaultError::InvalidFormat)
        ));

        // Tamper version byte -> UnsupportedVersion.
        let mut tampered_version = encrypted.clone();
        tampered_version[4] ^= 0x01;
        assert!(matches!(
            decrypt(&tampered_version, password),
            Err(VaultError::UnsupportedVersion(0x00))
        ));

        // Tamper salt -> WrongPasswordOrCorrupted.
        let mut tampered_salt = encrypted.clone();
        tampered_salt[HEADER_LEN] ^= 0x80;
        assert!(matches!(
            decrypt(&tampered_salt, password),
            Err(VaultError::WrongPasswordOrCorrupted)
        ));

        // Tamper nonce -> WrongPasswordOrCorrupted.
        let mut tampered_nonce = encrypted.clone();
        tampered_nonce[HEADER_LEN + SALT_LEN] ^= 0x40;
        assert!(matches!(
            decrypt(&tampered_nonce, password),
            Err(VaultError::WrongPasswordOrCorrupted)
        ));

        // Tamper ciphertext body -> WrongPasswordOrCorrupted.
        let mut tampered_ct = encrypted.clone();
        tampered_ct[HEADER_LEN + SALT_LEN + NONCE_LEN] ^= 0x01;
        assert!(matches!(
            decrypt(&tampered_ct, password),
            Err(VaultError::WrongPasswordOrCorrupted)
        ));

        // Tamper trailing GCM authentication tag -> WrongPasswordOrCorrupted.
        let mut tampered_tag = encrypted.clone();
        let last = tampered_tag.len() - 1;
        tampered_tag[last] ^= 0x01;
        assert!(matches!(
            decrypt(&tampered_tag, password),
            Err(VaultError::WrongPasswordOrCorrupted)
        ));

        // Verify AAD enforcement directly: encrypt the same salt/nonce/key with wrong AAD,
        // then prepend valid v1 header -> decrypt must reject it.
        let salt: [u8; SALT_LEN] = [0x11; SALT_LEN];
        let nonce_bytes: [u8; NONCE_LEN] = [0x22; NONCE_LEN];
        let key = derive_key(password, &salt).expect("derive_key should succeed");
        let cipher = Aes256Gcm::new_from_slice(key.as_ref()).expect("cipher init should succeed");
        let bad_aad_ct = cipher
            .encrypt(
                &Nonce::<Aes256Gcm>::from(nonce_bytes),
                Payload {
                    msg: plaintext,
                    aad: b"NOXS\x02",
                },
            )
            .expect("raw encrypt should succeed");

        let mut forged = Vec::with_capacity(HEADER_LEN + SALT_LEN + NONCE_LEN + bad_aad_ct.len());
        forged.extend_from_slice(VAULT_MAGIC);
        forged.push(VAULT_FORMAT_VERSION);
        forged.extend_from_slice(&salt);
        forged.extend_from_slice(&nonce_bytes);
        forged.extend_from_slice(&bad_aad_ct);

        assert!(matches!(
            decrypt(&forged, password),
            Err(VaultError::WrongPasswordOrCorrupted)
        ));
    }

    #[test]
    fn invalid_magic_unsupported_version_and_truncated_input() {
        let password = b"any-password";

        assert!(matches!(decrypt(b"", password), Err(VaultError::InvalidFormat)));
        assert!(matches!(
            decrypt(b"NOX", password),
            Err(VaultError::InvalidFormat)
        ));

        let mut bad_magic = vec![0u8; MIN_VAULT_LEN];
        bad_magic[..4].copy_from_slice(b"XXXX");
        bad_magic[4] = VAULT_FORMAT_VERSION;
        assert!(matches!(
            decrypt(&bad_magic, password),
            Err(VaultError::InvalidFormat)
        ));

        // Unsupported version detected even on short buffer.
        assert!(matches!(
            decrypt(b"NOXS\x02", password),
            Err(VaultError::UnsupportedVersion(0x02))
        ));
        assert!(matches!(
            decrypt(b"NOXS\x00", password),
            Err(VaultError::UnsupportedVersion(0x00))
        ));

        // Valid header but truncated below minimum length (49 bytes).
        let mut truncated = vec![0u8; MIN_VAULT_LEN - 1];
        truncated[..4].copy_from_slice(VAULT_MAGIC);
        truncated[4] = VAULT_FORMAT_VERSION;
        assert!(matches!(
            decrypt(&truncated, password),
            Err(VaultError::InvalidFormat)
        ));
    }
}
