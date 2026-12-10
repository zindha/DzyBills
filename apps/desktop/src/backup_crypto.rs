//! Streaming AES-256-GCM backup encryption and a DPAPI-protected local key.

use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use rand::RngCore;

const MAGIC: &[u8; 5] = b"DZBE1";
const CHUNK: usize = 1024 * 1024;

/// Loads the per-user backup key, creating one protected by Windows DPAPI.
///
/// # Errors
///
/// Returns an error when the key file cannot be read/written or DPAPI rejects it.
pub(crate) fn load_or_create_key(data_root: &Path) -> Result<[u8; 32], String> {
    let path = data_root.join("backup-key.bin");
    if path.exists() {
        let protected = std::fs::read(&path)
            .map_err(|error| format!("Could not read the backup key: {error}"))?;
        let raw = protect::unprotect(&protected)?;
        return raw
            .try_into()
            .map_err(|_| "Backup key has an invalid length.".to_owned());
    }
    let mut key = [0_u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut key);
    let protected = protect::protect(&key)?;
    std::fs::create_dir_all(data_root)
        .map_err(|error| format!("Could not create the data folder: {error}"))?;
    std::fs::write(&path, protected)
        .map_err(|error| format!("Could not save the protected backup key: {error}"))?;
    Ok(key)
}

/// Protects a recovery key with Windows DPAPI for local automation.
///
/// # Errors
///
/// Returns an error when DPAPI rejects the key.
pub(crate) fn protect_key(key: &[u8]) -> Result<Vec<u8>, String> {
    protect::protect(key)
}

/// Encrypts a file into a chunked AES-256-GCM envelope.
///
/// # Errors
///
/// Returns an error for I/O or authentication failures.
pub(crate) fn encrypt_file(source: &Path, target: &Path, key: &[u8; 32]) -> Result<(), String> {
    let mut input =
        File::open(source).map_err(|error| format!("Could not open the snapshot: {error}"))?;
    let mut output = File::create(target)
        .map_err(|error| format!("Could not create the encrypted backup: {error}"))?;
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|_| "Invalid backup key.".to_owned())?;
    let mut prefix = [0_u8; 4];
    rand::rngs::OsRng.fill_bytes(&mut prefix);
    output.write_all(MAGIC).map_err(io("write"))?;
    output.write_all(&prefix).map_err(io("write"))?;
    let mut buffer = vec![0_u8; CHUNK];
    let mut counter = 0_u64;
    loop {
        let read = input.read(&mut buffer).map_err(io("read"))?;
        if read == 0 {
            break;
        }
        let nonce = nonce(prefix, counter);
        let sealed = cipher
            .encrypt(Nonce::from_slice(&nonce), &buffer[..read])
            .map_err(|_| "Could not encrypt the backup chunk.".to_owned())?;
        output
            .write_all(
                &(u32::try_from(read).map_err(|_| "Backup chunk is too large.".to_owned())?)
                    .to_le_bytes(),
            )
            .map_err(io("write"))?;
        output.write_all(&sealed).map_err(io("write"))?;
        counter = counter.wrapping_add(1);
    }
    output
        .write_all(&0_u32.to_le_bytes())
        .map_err(io("write"))?;
    output.flush().map_err(io("flush"))
}

/// Decrypts a chunked AES-256-GCM backup envelope.
///
/// # Errors
///
/// Returns an error for I/O, format or authentication failures.
pub(crate) fn decrypt_file(source: &Path, target: &Path, key: &[u8; 32]) -> Result<(), String> {
    let mut input = File::open(source)
        .map_err(|error| format!("Could not open the encrypted backup: {error}"))?;
    let mut output = File::create(target)
        .map_err(|error| format!("Could not create the decrypted backup: {error}"))?;
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|_| "Invalid backup key.".to_owned())?;
    let mut magic = [0_u8; 5];
    input.read_exact(&mut magic).map_err(io("read"))?;
    if &magic != MAGIC {
        return Err("This is not a DzyBills encrypted backup.".to_owned());
    }
    let mut prefix = [0_u8; 4];
    input.read_exact(&mut prefix).map_err(io("read"))?;
    let mut counter = 0_u64;
    loop {
        let mut length = [0_u8; 4];
        input.read_exact(&mut length).map_err(io("read"))?;
        let length = u32::from_le_bytes(length) as usize;
        if length == 0 {
            break;
        }
        if length > CHUNK {
            return Err("Encrypted backup chunk is too large.".to_owned());
        }
        let mut sealed = vec![0_u8; length + 16];
        input.read_exact(&mut sealed).map_err(io("read"))?;
        let nonce = nonce(prefix, counter);
        let plain = cipher
            .decrypt(Nonce::from_slice(&nonce), sealed.as_slice())
            .map_err(|_| "Backup authentication failed; the file or key is wrong.".to_owned())?;
        output.write_all(&plain).map_err(io("write"))?;
        counter = counter.wrapping_add(1);
    }
    output.flush().map_err(io("flush"))
}

fn nonce(prefix: [u8; 4], counter: u64) -> [u8; 12] {
    let mut nonce = [0_u8; 12];
    nonce[..4].copy_from_slice(&prefix);
    nonce[4..].copy_from_slice(&counter.to_le_bytes());
    nonce
}

fn io(action: &'static str) -> impl FnOnce(std::io::Error) -> String {
    move |error| format!("Could not {action} the backup file: {error}")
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
                .map_err(|_| "Backup key is too large.".to_owned())?,
            pbData: plain.as_ptr().cast_mut(),
        };
        let mut output = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: ptr::null_mut(),
        };
        let ok = unsafe {
            CryptProtectData(
                &input,
                ptr::null(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 {
            return Err(format!(
                "Windows DPAPI could not protect the backup key: {}",
                std::io::Error::last_os_error()
            ));
        }
        let bytes =
            unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec() };
        unsafe { LocalFree(output.pbData as HLOCAL) };
        Ok(bytes)
    }

    pub(super) fn unprotect(protected: &[u8]) -> Result<Vec<u8>, String> {
        let input = CRYPT_INTEGER_BLOB {
            cbData: u32::try_from(protected.len())
                .map_err(|_| "Protected backup key is too large.".to_owned())?,
            pbData: protected.as_ptr().cast_mut(),
        };
        let mut output = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: ptr::null_mut(),
        };
        let ok = unsafe {
            CryptUnprotectData(
                &input,
                ptr::null_mut(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 {
            return Err(format!(
                "Windows DPAPI could not unlock the backup key: {}",
                std::io::Error::last_os_error()
            ));
        }
        let bytes =
            unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec() };
        unsafe { LocalFree(output.pbData as HLOCAL) };
        Ok(bytes)
    }
}

#[cfg(not(windows))]
mod protect {
    pub(super) fn protect(_plain: &[u8]) -> Result<Vec<u8>, String> {
        Err("Encrypted backups require Windows DPAPI on this build.".to_owned())
    }

    pub(super) fn unprotect(_protected: &[u8]) -> Result<Vec<u8>, String> {
        Err("Encrypted backups require Windows DPAPI on this build.".to_owned())
    }
}
