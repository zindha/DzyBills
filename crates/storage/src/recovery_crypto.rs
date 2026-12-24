//! Cryptographic primitives used by local account recovery.

use argon2::{Argon2, PasswordHash, PasswordVerifier};
use ed25519_dalek::{Signature, VerifyingKey};
use rand::{RngCore, rngs::OsRng};
use thiserror::Error;
use totp_rs::{Algorithm, TOTP as Totp};

/// Errors produced while creating or verifying account-recovery credentials.
#[derive(Debug, Error)]
pub enum RecoveryError {
    /// The TOTP secret or code is malformed, or the code is invalid or replayed.
    #[error("recovery code is invalid")]
    InvalidTotp,
    /// A cryptographic operation failed.
    #[error("recovery cryptographic operation failed: {0}")]
    Crypto(String),
    /// Windows user-bound secret protection is unavailable on this platform.
    #[error("Windows user-bound secret protection is unsupported on this platform")]
    UnsupportedPlatform,
}

/// Generates a random 160-bit secret suitable for RFC 6238 TOTP.
///
/// # Errors
/// Returns an error when the operating system cannot supply randomness.
pub fn generate_totp_secret() -> Result<Vec<u8>, RecoveryError> {
    let mut secret = vec![0; 20];
    OsRng
        .try_fill_bytes(&mut secret)
        .map_err(|_| RecoveryError::Crypto("randomness unavailable".into()))?;
    Ok(secret)
}

/// Builds the recovery TOTP configuration for the named account.
///
/// # Errors
/// Returns [`RecoveryError::InvalidTotp`] if the secret cannot produce a valid TOTP.
pub fn totp_for_secret(secret: &[u8], username: &str) -> Result<Totp, RecoveryError> {
    Totp::new(
        Algorithm::SHA1,
        6,
        1,
        30,
        secret.to_vec(),
        Some("DzyBills".into()),
        username.into(),
    )
    .map_err(|_| RecoveryError::InvalidTotp)
}

/// Verifies a numeric six-digit code and returns its matched time step.
///
/// A previously accepted step is rejected, even when it falls within the TOTP skew window.
///
/// # Errors
/// Returns [`RecoveryError::InvalidTotp`] for malformed, invalid, or replayed codes.
pub fn verify_totp(
    secret: &[u8],
    code: &str,
    now: u64,
    last_step: Option<u64>,
) -> Result<u64, RecoveryError> {
    if code.len() != 6 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(RecoveryError::InvalidTotp);
    }
    let mut totp = totp_for_secret(secret, "recovery")?;
    // Version 5 returns only a boolean. Check each exact step so replay protection
    // records the matched counter even when the authenticator clock differs.
    let current = now / totp.step;
    let skew = u64::from(totp.skew);
    totp.skew = 0;
    let step = (current.saturating_sub(skew)..=current.saturating_add(skew))
        .find(|step| {
            step.checked_mul(totp.step)
                .is_some_and(|time| totp.check(code, time))
        })
        .ok_or(RecoveryError::InvalidTotp)?;
    if last_step.is_some_and(|previous| step <= previous) {
        return Err(RecoveryError::InvalidTotp);
    }
    Ok(step)
}

/// Protects a recovery secret using the current Windows user's DPAPI key.
///
/// # Errors
/// Returns an error if DPAPI fails or this platform does not support user-bound protection.
pub fn protect_secret(secret: &[u8]) -> Result<Vec<u8>, RecoveryError> {
    #[cfg(windows)]
    {
        dpapi::protect(secret).map_err(RecoveryError::Crypto)
    }
    #[cfg(not(windows))]
    {
        let _ = secret;
        Err(RecoveryError::UnsupportedPlatform)
    }
}

/// Unprotects a recovery secret using the current Windows user's DPAPI key.
///
/// # Errors
/// Returns an error if DPAPI fails or this platform does not support user-bound protection.
pub fn unprotect_secret(protected: &[u8]) -> Result<Vec<u8>, RecoveryError> {
    #[cfg(windows)]
    {
        dpapi::unprotect(protected).map_err(RecoveryError::Crypto)
    }
    #[cfg(not(windows))]
    {
        let _ = protected;
        Err(RecoveryError::UnsupportedPlatform)
    }
}

/// Hashes a backup code with Argon2 and a fresh random salt.
///
/// # Errors
/// Returns an error for an empty normalized code or hashing failure.
pub fn hash_backup_code(code: &str) -> Result<String, RecoveryError> {
    let normalized = normalize_backup_code(code);
    if normalized.is_empty() {
        return Err(RecoveryError::Crypto("invalid backup code".into()));
    }
    crate::hash_password(&normalized)
        .map_err(|_| RecoveryError::Crypto("backup code hashing failed".into()))
}

/// Verifies a backup code, ignoring surrounding whitespace, case, and hyphens.
///
/// # Errors
/// Returns an error if the stored hash cannot be parsed.
pub fn verify_backup_code(code: &str, hash: &str) -> Result<bool, RecoveryError> {
    let parsed =
        PasswordHash::new(hash).map_err(|error| RecoveryError::Crypto(error.to_string()))?;
    let normalized = normalize_backup_code(code);
    Ok(!normalized.is_empty()
        && Argon2::default()
            .verify_password(normalized.as_bytes(), &parsed)
            .is_ok())
}

/// Verifies a signed support approval payload using its Ed25519 public key.
///
/// # Errors
/// Returns an error if the public key or signature is malformed or verification fails.
pub fn verify_support_signature(
    public_key: &[u8; 32],
    payload: &[u8],
    signature: &[u8; 64],
) -> Result<(), RecoveryError> {
    let key = VerifyingKey::from_bytes(public_key)
        .map_err(|error| RecoveryError::Crypto(error.to_string()))?;
    let signature = Signature::from_bytes(signature);
    key.verify_strict(payload, &signature)
        .map_err(|error| RecoveryError::Crypto(error.to_string()))
}

fn normalize_backup_code(code: &str) -> String {
    code.trim()
        .chars()
        .filter(|character| *character != '-')
        .flat_map(char::to_uppercase)
        .collect()
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod dpapi {
    use std::ptr;

    use windows_sys::Win32::Foundation::{HLOCAL, LocalFree};
    use windows_sys::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    };

    struct DpapiBuffer(*mut u8);

    impl Drop for DpapiBuffer {
        fn drop(&mut self) {
            // SAFETY: this pointer is the allocation returned by a successful DPAPI call.
            unsafe {
                LocalFree(self.0 as HLOCAL);
            }
        }
    }

    pub(super) fn protect(plain: &[u8]) -> Result<Vec<u8>, String> {
        transform(plain, true)
    }

    pub(super) fn unprotect(protected: &[u8]) -> Result<Vec<u8>, String> {
        transform(protected, false)
    }

    fn transform(input_bytes: &[u8], encrypt: bool) -> Result<Vec<u8>, String> {
        if input_bytes.is_empty() {
            return Err("empty recovery secret".into());
        }
        let input = CRYPT_INTEGER_BLOB {
            cbData: u32::try_from(input_bytes.len())
                .map_err(|_| "secret is too large".to_owned())?,
            // SAFETY: DPAPI reads only cbData bytes during this synchronous call; input_bytes
            // outlives the call and remains immutable for its duration.
            pbData: input_bytes.as_ptr().cast_mut(),
        };
        let mut output = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: ptr::null_mut(),
        };
        // SAFETY: input and output point to valid blobs for the duration of the call. A null
        // optional description, entropy, and prompt are permitted by the DPAPI contract.
        let success = unsafe {
            if encrypt {
                CryptProtectData(
                    &raw const input,
                    ptr::null(),
                    ptr::null(),
                    ptr::null(),
                    ptr::null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &raw mut output,
                )
            } else {
                CryptUnprotectData(
                    &raw const input,
                    ptr::null_mut(),
                    ptr::null(),
                    ptr::null(),
                    ptr::null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &raw mut output,
                )
            }
        };
        if success == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let output_len = output.cbData as usize;
        let output = DpapiBuffer(output.pbData);
        if output.0.is_null() || output_len == 0 || output_len > isize::MAX as usize {
            return Err("invalid DPAPI output".into());
        }
        // SAFETY: successful DPAPI calls allocate output with LocalAlloc. The slice is copied
        // before DpapiBuffer releases that allocation.
        Ok(unsafe { std::slice::from_raw_parts(output.0, output_len).to_vec() })
    }
}

#[cfg(test)]
mod tests {
    use ed25519_dalek::{Signer, SigningKey};

    use super::{
        RecoveryError, generate_totp_secret, hash_backup_code, protect_secret, totp_for_secret,
        unprotect_secret, verify_backup_code, verify_support_signature, verify_totp,
    };

    const NOW: u64 = 1_800_000_000;
    const SECRET: &[u8] = b"12345678901234567890";

    #[test]
    fn totp_handles_timestamp_boundaries_and_enrollment() {
        let totp = totp_for_secret(SECRET, "owner").unwrap();
        assert!(totp.get_url().starts_with("otpauth://totp/DzyBills:owner?"));
        assert_eq!(totp.get_secret_base32(), "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ");
        assert_eq!(verify_totp(SECRET, "755224", 0, None).unwrap(), 0);
        assert_eq!(verify_totp(SECRET, "287082", 0, None).unwrap(), 1);
        assert!(verify_totp(SECRET, "359152", 0, None).is_err());
        let code = totp.generate(u64::MAX);
        assert_eq!(
            verify_totp(SECRET, &code, u64::MAX, None).unwrap(),
            u64::MAX / 30
        );
    }

    #[test]
    fn totp_accepts_current_adjacent_steps_and_returns_the_matched_step() {
        let totp = totp_for_secret(SECRET, "owner").unwrap();
        for (timestamp, expected_step) in [
            (NOW, NOW / 30),
            (NOW - 30, NOW / 30 - 1),
            (NOW + 30, NOW / 30 + 1),
        ] {
            let code = totp.generate(timestamp);
            assert_eq!(
                verify_totp(SECRET, &code, NOW, None).unwrap(),
                expected_step
            );
        }
    }

    #[test]
    fn totp_rejects_malformed_codes_secrets_and_replayed_steps() {
        assert!(verify_totp(SECRET, "12x456", NOW, None).is_err());
        assert!(verify_totp(SECRET, "12345", NOW, None).is_err());
        assert!(totp_for_secret(b"", "owner").is_err());
        assert!(totp_for_secret(b"tiny", "owner").is_err());
        assert_eq!(verify_totp(SECRET, "287082", 59, Some(0)).unwrap(), 1);
        assert!(verify_totp(SECRET, "287082", 59, Some(2)).is_err());
        assert!(verify_totp(SECRET, "287082", 90, None).is_err());

        let totp = totp_for_secret(SECRET, "owner").unwrap();
        let code = totp.generate(NOW);
        assert!(matches!(
            verify_totp(SECRET, &code, NOW, Some(NOW / 30)),
            Err(RecoveryError::InvalidTotp)
        ));
    }

    #[test]
    fn generated_totp_secret_is_sufficiently_long() {
        let secret = generate_totp_secret().unwrap();
        assert_eq!(secret.len(), 20);
        assert_ne!(secret, generate_totp_secret().unwrap());
    }

    #[test]
    fn backup_codes_require_more_than_separators() {
        assert!(hash_backup_code(" --- ").is_err());
        assert!(!verify_backup_code(" --- ", &crate::hash_password("").unwrap()).unwrap());
    }

    #[test]
    fn backup_code_hashes_verify_normalized_values_and_use_independent_salts() {
        let first = hash_backup_code(" abcd-1234 ").unwrap();
        let second = hash_backup_code(" abcd-1234 ").unwrap();
        assert_ne!(first, second);
        assert!(verify_backup_code("ABCD1234", &first).unwrap());
        assert!(!verify_backup_code("ABCD1235", &first).unwrap());
    }

    #[test]
    fn support_signature_verifies_payload_and_rejects_tampering_or_wrong_key() {
        let signing_key = SigningKey::from_bytes(&[7; 32]);
        let signature = signing_key.sign(b"approval");
        let public_key = signing_key.verifying_key().to_bytes();
        assert!(verify_support_signature(&public_key, b"approval", &signature.to_bytes()).is_ok());
        assert!(verify_support_signature(&public_key, b"changed", &signature.to_bytes()).is_err());
        let other_key = SigningKey::from_bytes(&[8; 32]).verifying_key().to_bytes();
        assert!(verify_support_signature(&other_key, b"approval", &signature.to_bytes()).is_err());
        let mut changed_signature = signature.to_bytes();
        changed_signature[0] ^= 1;
        assert!(verify_support_signature(&public_key, b"approval", &changed_signature).is_err());
    }

    #[cfg(not(windows))]
    #[test]
    fn secret_protection_is_explicitly_unsupported_off_windows() {
        assert!(matches!(
            protect_secret(b"secret"),
            Err(RecoveryError::UnsupportedPlatform)
        ));
        assert!(matches!(
            unprotect_secret(b"ciphertext"),
            Err(RecoveryError::UnsupportedPlatform)
        ));
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires a test blob protected under a second Windows profile on this machine"]
    fn dpapi_rejects_other_user_blob() {
        // Supply a known-good current-user DPAPI blob of test bytes produced under profile A.
        // Run this check under profile B on the same machine.
        let path = std::env::var_os("DZYBILLS_DPAPI_TEST_BLOB").expect("set a shared fixture path");
        let blob = std::fs::read(path).unwrap();
        assert!(blob.len() > SECRET.len());
        assert!(unprotect_secret(&blob).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn dpapi_protection_round_trips_and_rejects_corrupt_data() {
        assert!(protect_secret(b"").is_err());
        let protected = protect_secret(b"secret").unwrap();
        assert_ne!(protected, b"secret");
        assert_eq!(unprotect_secret(&protected).unwrap(), b"secret");
        assert!(unprotect_secret(b"corrupt").is_err());
    }
}
