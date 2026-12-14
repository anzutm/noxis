use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::crypto;
use crate::error::VaultError;

/// Minimum allowed generated password length.
pub const MIN_PASSWORD_LEN: usize = 8;

/// Maximum allowed generated password length.
pub const MAX_PASSWORD_LEN: usize = 128;

const UPPERCASE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const LOWERCASE: &[u8] = b"abcdefghijklmnopqrstuvwxyz";
const DIGITS: &[u8] = b"0123456789";
const SYMBOLS: &[u8] = b"!@#$%^&*()-_=+[]{}|;:,.<>?";
const AMBIGUOUS: &[u8] = b"Il1O0|";

/// Configuration options for CSPRNG password generation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasswordGenOptions {
    pub length: usize,
    pub uppercase: bool,
    pub lowercase: bool,
    pub digits: bool,
    pub symbols: bool,
    pub exclude_ambiguous: bool,
}

impl Default for PasswordGenOptions {
    fn default() -> Self {
        Self {
            length: 20,
            uppercase: true,
            lowercase: true,
            digits: true,
            symbols: true,
            exclude_ambiguous: false,
        }
    }
}

fn filter_charset(charset: &[u8], exclude_ambiguous: bool) -> Vec<u8> {
    if !exclude_ambiguous {
        return charset.to_vec();
    }
    charset
        .iter()
        .copied()
        .filter(|b| !AMBIGUOUS.contains(b))
        .collect()
}

/// Sample a uniform index in `0..bound` using OS CSPRNG rejection sampling (zero modulo bias).
fn random_index(bound: usize) -> Result<usize, VaultError> {
    if bound == 0 {
        return Err(VaultError::CryptoError);
    }
    if bound == 1 {
        return Ok(0);
    }

    let b = bound as u64;
    let total: u64 = 1u64 << 32;
    let limit = total - (total % b);

    loop {
        let raw = u32::from_le_bytes(crypto::fill_random::<4>()?) as u64;
        if raw < limit {
            return Ok((raw % b) as usize);
        }
    }
}

/// Generate a strong random password meeting `options`, guaranteeing at least one character
/// from each enabled character set and shuffling with CSPRNG Fisher-Yates.
pub fn generate_password(options: &PasswordGenOptions) -> Result<Zeroizing<String>, VaultError> {
    let mut enabled_sets: Vec<Vec<u8>> = Vec::with_capacity(4);

    if options.uppercase {
        enabled_sets.push(filter_charset(UPPERCASE, options.exclude_ambiguous));
    }
    if options.lowercase {
        enabled_sets.push(filter_charset(LOWERCASE, options.exclude_ambiguous));
    }
    if options.digits {
        enabled_sets.push(filter_charset(DIGITS, options.exclude_ambiguous));
    }
    if options.symbols {
        enabled_sets.push(filter_charset(SYMBOLS, options.exclude_ambiguous));
    }

    if enabled_sets.is_empty() {
        return Err(VaultError::InvalidInput(
            "at least one character set must be enabled".to_string(),
        ));
    }

    let min_len = MIN_PASSWORD_LEN.max(enabled_sets.len());
    if options.length < min_len {
        return Err(VaultError::InvalidInput(format!(
            "password length must be at least {min_len}"
        )));
    }
    if options.length > MAX_PASSWORD_LEN {
        return Err(VaultError::InvalidInput(format!(
            "password length must be at most {MAX_PASSWORD_LEN}"
        )));
    }

    let mut pool: Vec<u8> = Vec::new();
    for set in &enabled_sets {
        pool.extend_from_slice(set);
    }

    let mut buf = Zeroizing::new(Vec::<u8>::with_capacity(options.length));

    // Guarantee at least one character from each enabled character set.
    for set in &enabled_sets {
        let idx = random_index(set.len())?;
        buf.push(set[idx]);
    }

    // Fill remaining positions uniformly from the combined pool.
    while buf.len() < options.length {
        let idx = random_index(pool.len())?;
        buf.push(pool[idx]);
    }

    // CSPRNG Fisher-Yates shuffle.
    for i in (1..buf.len()).rev() {
        let j = random_index(i + 1)?;
        buf.swap(i, j);
    }

    let owned = std::mem::take(&mut *buf);
    let password = String::from_utf8(owned).map_err(|_| VaultError::CryptoError)?;
    Ok(Zeroizing::new(password))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_options_generate_strong_unique_passwords() {
        let opts = PasswordGenOptions::default();
        let pw1 = generate_password(&opts).expect("generation should succeed");
        let pw2 = generate_password(&opts).expect("second generation should succeed");

        assert_eq!(pw1.len(), 20);
        assert_eq!(pw2.len(), 20);
        assert_ne!(&*pw1, &*pw2);

        for pw in [&*pw1, &*pw2] {
            assert!(pw.bytes().any(|b| UPPERCASE.contains(&b)));
            assert!(pw.bytes().any(|b| LOWERCASE.contains(&b)));
            assert!(pw.bytes().any(|b| DIGITS.contains(&b)));
            assert!(pw.bytes().any(|b| SYMBOLS.contains(&b)));
        }
    }

    #[test]
    fn charset_subset_and_exclude_ambiguous() {
        let digits_only = PasswordGenOptions {
            length: 32,
            uppercase: false,
            lowercase: false,
            digits: true,
            symbols: false,
            exclude_ambiguous: true,
        };
        let pw = generate_password(&digits_only).expect("digits-only generation should succeed");
        assert_eq!(pw.len(), 32);
        assert!(pw.bytes().all(|b| DIGITS.contains(&b) && !AMBIGUOUS.contains(&b)));

        let all_no_ambig = PasswordGenOptions {
            length: 64,
            uppercase: true,
            lowercase: true,
            digits: true,
            symbols: true,
            exclude_ambiguous: true,
        };
        let pw2 = generate_password(&all_no_ambig).expect("no-ambiguous generation should succeed");
        assert_eq!(pw2.len(), 64);
        assert!(pw2.bytes().all(|b| !AMBIGUOUS.contains(&b)));
        assert!(pw2.bytes().any(|b| UPPERCASE.contains(&b)));
        assert!(pw2.bytes().any(|b| LOWERCASE.contains(&b)));
        assert!(pw2.bytes().any(|b| DIGITS.contains(&b)));
        assert!(pw2.bytes().any(|b| SYMBOLS.contains(&b)));
    }

    #[test]
    fn invalid_options_rejected() {
        let empty_charset = PasswordGenOptions {
            length: 16,
            uppercase: false,
            lowercase: false,
            digits: false,
            symbols: false,
            exclude_ambiguous: false,
        };
        assert!(matches!(
            generate_password(&empty_charset),
            Err(VaultError::InvalidInput(_))
        ));

        let too_short = PasswordGenOptions {
            length: MIN_PASSWORD_LEN - 1,
            ..PasswordGenOptions::default()
        };
        assert!(matches!(
            generate_password(&too_short),
            Err(VaultError::InvalidInput(_))
        ));

        let too_long = PasswordGenOptions {
            length: MAX_PASSWORD_LEN + 1,
            ..PasswordGenOptions::default()
        };
        assert!(matches!(
            generate_password(&too_long),
            Err(VaultError::InvalidInput(_))
        ));
    }
}
