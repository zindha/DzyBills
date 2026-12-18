//! At-rest protection for the remote-sync device secret.
//!
//! On Windows the secret is protected with DPAPI (per-user) and stored as
//! `dpapi:v1:<base64>`. Legacy plaintext values (no prefix) still load and
//! are re-protected on the next save. Non-Windows builds keep a prefixed
//! plaintext form; the desktop app targets Windows, where DPAPI applies.

use base64::{Engine as _, engine::general_purpose::STANDARD};

use super::StorageError;

const DPAPI_PREFIX: &str = "dpapi:v1:";
const PLAIN_PREFIX: &str = "plain:v1:";

pub(crate) fn protect_secret(secret: &str) -> Result<String, StorageError> {
    #[cfg(windows)]
    {
        let protected =
            protect::protect(secret.as_bytes()).map_err(StorageError::RemoteConfiguration)?;
        Ok(format!("{DPAPI_PREFIX}{}", STANDARD.encode(protected)))
    }
    #[cfg(not(windows))]
    {
        Ok(format!("{PLAIN_PREFIX}{secret}"))
    }
}

pub(crate) fn unprotect_secret(stored: &str) -> Result<String, StorageError> {
    if let Some(encoded) = stored.strip_prefix(DPAPI_PREFIX) {
        #[cfg(windows)]
        {
            let bytes = STANDARD.decode(encoded).map_err(|_| {
                StorageError::RemoteConfiguration("stored device secret is corrupt".to_owned())
            })?;
            let plain = protect::unprotect(&bytes).map_err(StorageError::RemoteConfiguration)?;
            return String::from_utf8(plain).map_err(|_| {
                StorageError::RemoteConfiguration("stored device secret is not text".to_owned())
            });
        }
        #[cfg(not(windows))]
        {
            let _ = encoded;
            return Err(StorageError::RemoteConfiguration(
                "stored device secret needs Windows DPAPI".to_owned(),
            ));
        }
    }
    if let Some(plain) = stored.strip_prefix(PLAIN_PREFIX) {
        return Ok(plain.to_owned());
    }
    // Legacy plaintext written before at-rest protection existed.
    Ok(stored.to_owned())
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod protect {
    use std::ptr;

    use windows_sys::Win32::Foundation::{HLOCAL, LocalFree};
    use windows_sys::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    };

    pub(super) fn protect(plain: &[u8]) -> Result<Vec<u8>, String> {
        let input = CRYPT_INTEGER_BLOB {
            cbData: u32::try_from(plain.len())
                .map_err(|_| "Device secret is too large.".to_owned())?,
            // SAFETY: CryptProtectData only reads cbData bytes from pbData
            // during the call; `plain` outlives the call.
            pbData: plain.as_ptr().cast_mut(),
        };
        let mut output = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: ptr::null_mut(),
        };
        let ok = unsafe {
            CryptProtectData(
                &raw const input,
                ptr::null(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &raw mut output,
            )
        };
        if ok == 0 {
            return Err(format!(
                "Windows DPAPI could not protect the device secret: {}",
                std::io::Error::last_os_error()
            ));
        }
        // SAFETY: on success DPAPI owns output.pbData; copy it out, then
        // free it with LocalFree as the API contract requires.
        let bytes =
            unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec() };
        unsafe {
            LocalFree(output.pbData as HLOCAL);
        }
        Ok(bytes)
    }

    pub(super) fn unprotect(protected: &[u8]) -> Result<Vec<u8>, String> {
        let input = CRYPT_INTEGER_BLOB {
            cbData: u32::try_from(protected.len())
                .map_err(|_| "Stored device secret is too large.".to_owned())?,
            // SAFETY: CryptUnprotectData only reads cbData bytes from
            // pbData during the call; `protected` outlives the call.
            pbData: protected.as_ptr().cast_mut(),
        };
        let mut output = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: ptr::null_mut(),
        };
        let ok = unsafe {
            CryptUnprotectData(
                &raw const input,
                ptr::null_mut(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &raw mut output,
            )
        };
        if ok == 0 {
            return Err(format!(
                "Windows DPAPI could not unlock the device secret: {}",
                std::io::Error::last_os_error()
            ));
        }
        // SAFETY: on success DPAPI owns output.pbData; copy it out, then
        // free it with LocalFree as the API contract requires.
        let bytes =
            unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec() };
        unsafe {
            LocalFree(output.pbData as HLOCAL);
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::{protect_secret, unprotect_secret};

    #[test]
    fn secret_round_trips_through_protection() {
        let secret = "0123456789abcdef0123456789abcdef";
        let stored = protect_secret(secret).unwrap();
        assert!(
            !stored.contains(secret),
            "stored form must not embed the secret"
        );
        assert_eq!(unprotect_secret(&stored).unwrap(), secret);
    }

    #[test]
    fn legacy_plaintext_loads_unchanged() {
        let legacy = "0123456789abcdef0123456789abcdef";
        assert_eq!(unprotect_secret(legacy).unwrap(), legacy);
    }
}
