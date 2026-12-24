//! Local database backup snapshots, staged restore, and restart handoff.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Local};
use dzybills_storage::{BackupInspection, Database, inspect_backup};
use serde::{Deserialize, Serialize};
use tokio::runtime::Runtime;

#[derive(Serialize, Deserialize)]
struct BackupManifest {
    format: u32,
    created_at: String,
    schema_version: i64,
    tenant_name: Option<String>,
    branch_name: Option<String>,
    invoices: i64,
    customers: i64,
    medicines: i64,
    #[serde(default)]
    encrypted: bool,
    #[serde(default)]
    evidence_files: u64,
}

/// Local backup schedule, retention, encryption and off-site folder settings.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct BackupSettings {
    pub(crate) schedule: String,
    pub(crate) retention: u32,
    pub(crate) offsite: String,
    pub(crate) encrypt: bool,
}

impl Default for BackupSettings {
    fn default() -> Self {
        Self {
            schedule: "manual".to_owned(),
            retention: 7,
            offsite: String::new(),
            encrypt: false,
        }
    }
}

impl BackupSettings {
    pub(crate) fn validate(&self) -> Result<(), String> {
        if !matches!(self.schedule.as_str(), "manual" | "daily" | "weekly") {
            return Err("Backup schedule must be manual, daily, or weekly.".to_owned());
        }
        if !(1..=365).contains(&self.retention) {
            return Err("Backup retention must be between 1 and 365.".to_owned());
        }
        if self.offsite.chars().count() > 1000 || self.offsite.chars().any(char::is_control) {
            return Err("Off-site folder path is invalid.".to_owned());
        }
        Ok(())
    }
}

pub(crate) fn read_settings(data_root: &Path) -> BackupSettings {
    std::fs::read_to_string(data_root.join("backup-settings.json"))
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .filter(|settings: &BackupSettings| settings.validate().is_ok())
        .unwrap_or_default()
}

pub(crate) fn save_settings(data_root: &Path, settings: &BackupSettings) -> Result<(), String> {
    settings.validate()?;
    if settings.encrypt && !data_root.join("backup-recovery-exported").exists() {
        return Err("Export the backup recovery key before enabling encrypted backups.".to_owned());
    }
    std::fs::create_dir_all(data_root)
        .map_err(|error| format!("Could not create the data folder: {error}"))?;
    let json = serde_json::to_string_pretty(settings)
        .map_err(|error| format!("Could not encode backup settings: {error}"))?;
    std::fs::write(data_root.join("backup-settings.json"), json)
        .map_err(|error| format!("Could not save backup settings: {error}"))
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct RestoreMarker {
    pub(crate) source: String,
    pub(crate) staged_at: String,
    pub(crate) schema_version: i64,
    pub(crate) tenant_name: Option<String>,
    pub(crate) branch_name: Option<String>,
    pub(crate) invoices: i64,
    pub(crate) customers: i64,
    pub(crate) medicines: i64,
    #[serde(default)]
    pub(crate) evidence_files: u64,
}

fn timestamp() -> String {
    chrono::Local::now().format("%Y%m%d-%H%M%S").to_string()
}

/// Writes a consistent snapshot and a manifest into a new timestamped folder.
#[cfg(test)]
pub(crate) fn create_backup(
    database: &Database,
    runtime: &Runtime,
    data_root: &Path,
) -> Result<PathBuf, String> {
    create_backup_with_settings(database, runtime, data_root, &BackupSettings::default())
}

/// Writes a snapshot with the configured encryption, retention and off-site copy.
pub(crate) fn create_backup_with_settings(
    database: &Database,
    runtime: &Runtime,
    data_root: &Path,
    settings: &BackupSettings,
) -> Result<PathBuf, String> {
    settings.validate()?;
    if settings.encrypt && !data_root.join("backup-recovery-exported").exists() {
        return Err(
            "Export the backup recovery key before writing an encrypted backup.".to_owned(),
        );
    }
    let backups = data_root.join("backups");
    std::fs::create_dir_all(&backups)
        .map_err(|error| format!("Could not create the backup folder: {error}"))?;
    let mut folder = backups.join(timestamp());
    let mut suffix = 1;
    while folder.exists() {
        folder = backups.join(format!("{}-{suffix}", timestamp()));
        suffix += 1;
    }
    std::fs::create_dir_all(&folder)
        .map_err(|error| format!("Could not create the backup folder: {error}"))?;
    let snapshot = folder.join("dzybills.sqlite");
    runtime
        .block_on(database.backup_to(&snapshot))
        .map_err(|error| format!("Could not write the database snapshot: {error}"))?;
    let inspection = runtime
        .block_on(inspect_backup(&snapshot))
        .map_err(|error| format!("The snapshot did not validate: {error}"))?;
    let key = if settings.encrypt {
        Some(load_or_create_key(data_root)?)
    } else {
        None
    };
    if let Some(key) = key.as_ref() {
        let encrypted = folder.join("dzybills.sqlite.enc");
        if let Err(error) = crate::backup_crypto::encrypt_file(&snapshot, &encrypted, key) {
            let _ = std::fs::remove_dir_all(&folder);
            return Err(error);
        }
        std::fs::remove_file(&snapshot)
            .map_err(|error| format!("Could not remove the plaintext snapshot: {error}"))?;
    }
    let evidence_files = match copy_evidence_for_backup(&folder, data_root, key.as_ref()) {
        Ok(count) => count,
        Err(error) => {
            let _ = std::fs::remove_dir_all(&folder);
            return Err(error);
        }
    };
    let manifest = BackupManifest {
        format: 2,
        created_at: Local::now().to_rfc3339(),
        schema_version: inspection.schema_version,
        tenant_name: inspection.tenant_name,
        branch_name: inspection.branch_name,
        invoices: inspection.invoices,
        customers: inspection.customers,
        medicines: inspection.medicines,
        encrypted: settings.encrypt,
        evidence_files,
    };
    let json = serde_json::to_string_pretty(&manifest)
        .map_err(|error| format!("Could not write the backup manifest: {error}"))?;
    std::fs::write(folder.join("backup.json"), json)
        .map_err(|error| format!("Could not write the backup manifest: {error}"))?;
    prune(&backups, settings.retention);
    let offsite = settings.offsite.trim();
    if !offsite.is_empty() {
        let root = PathBuf::from(offsite);
        std::fs::create_dir_all(&root)
            .map_err(|error| format!("Could not create the off-site folder: {error}"))?;
        let name = folder
            .file_name()
            .ok_or_else(|| "Backup folder has no name.".to_owned())?;
        let target = root.join(name);
        std::fs::create_dir_all(&target)
            .map_err(|error| format!("Could not create the off-site backup folder: {error}"))?;
        for file in ["dzybills.sqlite", "dzybills.sqlite.enc", "backup.json"] {
            let source = folder.join(file);
            if source.is_file() {
                std::fs::copy(&source, target.join(file)).map_err(|error| {
                    format!("Could not copy {file} to the off-site folder: {error}")
                })?;
            }
        }
        let evidence = folder.join("mobile-evidence");
        if evidence.is_dir() {
            copy_folder(&evidence, &target.join("mobile-evidence")).map_err(|error| {
                format!("Could not copy the phone evidence to the off-site folder: {error}")
            })?;
        }
        prune(&root, settings.retention);
    }
    Ok(folder)
}

fn load_or_create_key(data_root: &Path) -> Result<[u8; 32], String> {
    crate::backup_crypto::load_or_create_key(data_root)
}

fn evidence_root(data_root: &Path) -> PathBuf {
    data_root.join("mobile").join("bills")
}

fn is_safe_upload_id(name: &str) -> bool {
    name.len() == 36
        && name.bytes().enumerate().all(|(index, byte)| {
            if [8, 13, 18, 23].contains(&index) {
                byte == b'-'
            } else {
                byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)
            }
        })
}

/// Parses `page-N.jpg` (or `page-N.jpg.enc`) into its page number and encryption.
fn evidence_page(name: &str) -> Option<(u32, bool)> {
    let (stem, encrypted) = match name.strip_suffix(".enc") {
        Some(stem) => (stem, true),
        None => (name, false),
    };
    let rest = stem.strip_prefix("page-")?.strip_suffix(".jpg")?;
    if rest.is_empty() || !rest.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let page: u32 = rest.parse().ok()?;
    (1..=5).contains(&page).then_some((page, encrypted))
}

fn evidence_entries(data_root: &Path) -> Vec<(String, u32, PathBuf)> {
    let root = evidence_root(data_root);
    let mut entries = Vec::new();
    let Ok(directories) = std::fs::read_dir(&root) else {
        return entries;
    };
    for directory in directories.flatten() {
        let Some(upload_id) = directory.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !is_safe_upload_id(&upload_id) || !directory.path().is_dir() {
            continue;
        }
        let Ok(files) = std::fs::read_dir(directory.path()) else {
            continue;
        };
        for file in files.flatten() {
            let Some(name) = file.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let Some((page, encrypted)) = evidence_page(&name) else {
                continue;
            };
            if encrypted {
                continue;
            }
            let Ok(metadata) = std::fs::symlink_metadata(file.path()) else {
                continue;
            };
            if metadata.file_type().is_symlink()
                || !metadata.is_file()
                || metadata.len() > 750 * 1024
            {
                continue;
            }
            entries.push((upload_id.clone(), page, file.path()));
        }
    }
    entries.sort();
    entries
}

fn copy_evidence_for_backup(
    folder: &Path,
    data_root: &Path,
    key: Option<&[u8; 32]>,
) -> Result<u64, String> {
    let mut count = 0_u64;
    for (upload_id, page, source) in evidence_entries(data_root) {
        let file_name = if key.is_some() {
            format!("page-{page}.jpg.enc")
        } else {
            format!("page-{page}.jpg")
        };
        let target_dir = folder.join("mobile-evidence").join(&upload_id);
        std::fs::create_dir_all(&target_dir)
            .map_err(|error| format!("Could not create the evidence backup folder: {error}"))?;
        let target = target_dir.join(file_name);
        if let Some(key) = key {
            crate::backup_crypto::encrypt_file(&source, &target, key)?;
        } else {
            std::fs::copy(&source, &target)
                .map_err(|error| format!("Could not copy phone evidence: {error}"))?;
        }
        count += 1;
    }
    Ok(count)
}

fn copy_folder(source: &Path, target: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(target)?;
    for entry in std::fs::read_dir(source)? {
        let entry = entry?;
        let path = entry.path();
        let destination = target.join(entry.file_name());
        let metadata = std::fs::symlink_metadata(&path)?;
        if metadata.file_type().is_symlink() {
            continue;
        }
        if metadata.is_dir() {
            copy_folder(&path, &destination)?;
        } else if metadata.is_file() {
            std::fs::copy(&path, destination)?;
        }
    }
    Ok(())
}

/// Validates the backup's phone-evidence folder and stages it for restore.
fn stage_evidence(
    backup_folder: &Path,
    data_root: &Path,
    restore_dir: &Path,
) -> Result<u64, String> {
    let evidence = backup_folder.join("mobile-evidence");
    if !evidence.is_dir() {
        return Ok(0);
    }
    let staged = restore_dir.join("mobile-evidence");
    let mut count = 0_u64;
    let directories = std::fs::read_dir(&evidence)
        .map_err(|error| format!("Could not read the backup phone evidence: {error}"))?;
    for directory in directories {
        let directory = directory
            .map_err(|error| format!("Could not read the backup phone evidence: {error}"))?;
        let Some(upload_id) = directory.file_name().to_str().map(str::to_owned) else {
            return Err("The backup contains an invalid phone evidence entry.".to_owned());
        };
        let metadata = std::fs::symlink_metadata(directory.path())
            .map_err(|error| format!("Could not inspect the backup phone evidence: {error}"))?;
        if !is_safe_upload_id(&upload_id) || metadata.file_type().is_symlink() || !metadata.is_dir()
        {
            return Err("The backup contains an invalid phone evidence entry.".to_owned());
        }
        let files = std::fs::read_dir(directory.path())
            .map_err(|error| format!("Could not read the backup phone evidence: {error}"))?;
        for file in files {
            let file =
                file.map_err(|error| format!("Could not read the backup phone evidence: {error}"))?;
            let Some(name) = file.file_name().to_str().map(str::to_owned) else {
                return Err("The backup contains an invalid phone evidence file.".to_owned());
            };
            let Some((page, encrypted)) = evidence_page(&name) else {
                return Err(format!(
                    "The backup contains an unexpected phone evidence file: {name}"
                ));
            };
            let metadata = std::fs::symlink_metadata(file.path())
                .map_err(|error| format!("Could not inspect the backup phone evidence: {error}"))?;
            if metadata.file_type().is_symlink() || !metadata.is_file() {
                return Err("The backup contains an invalid phone evidence file.".to_owned());
            }
            let target_dir = staged.join(&upload_id);
            std::fs::create_dir_all(&target_dir)
                .map_err(|error| format!("Could not prepare the staged evidence: {error}"))?;
            let target = target_dir.join(format!("page-{page}.jpg"));
            if encrypted {
                let key = load_or_create_key(data_root)?;
                crate::backup_crypto::decrypt_file(&file.path(), &target, &key)?;
            } else {
                std::fs::copy(file.path(), &target)
                    .map_err(|error| format!("Could not stage phone evidence: {error}"))?;
            }
            let size = std::fs::metadata(&target)
                .map_err(|error| format!("Could not verify staged phone evidence: {error}"))?
                .len();
            if size > 750 * 1024 {
                return Err(
                    "A phone evidence image in the backup is larger than 750 KB.".to_owned(),
                );
            }
            count += 1;
        }
    }
    if count == 0 {
        let _ = std::fs::remove_dir_all(&staged);
    }
    Ok(count)
}

fn resolve_restore_input(input: &str) -> Result<PathBuf, String> {
    let input = PathBuf::from(input.trim());
    if input.as_os_str().is_empty() {
        return Err("Choose a backup folder or dzybills.sqlite file.".to_owned());
    }
    if input.is_file()
        && input
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("backup.json"))
    {
        return input
            .parent()
            .map(Path::to_path_buf)
            .ok_or_else(|| "Could not resolve the backup folder.".to_owned());
    }
    Ok(input)
}

/// Exports the DPAPI-protected backup key as a portable recovery file.
pub(crate) fn export_recovery_key(data_root: &Path, target: &str) -> Result<PathBuf, String> {
    let target = PathBuf::from(target.trim());
    if target.as_os_str().is_empty() {
        return Err("Choose a recovery-key file path.".to_owned());
    }
    let root = std::fs::canonicalize(data_root)
        .map_err(|error| format!("Could not resolve the data folder: {error}"))?;
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    let parent = std::fs::canonicalize(parent)
        .map_err(|error| format!("Could not resolve the recovery-key folder: {error}"))?;
    let resolved = parent.join(
        target
            .file_name()
            .ok_or_else(|| "Choose a recovery-key file path.".to_owned())?,
    );
    if resolved.starts_with(&root) {
        return Err(
            "Store the recovery key outside the DzyBills data and backup folders.".to_owned(),
        );
    }
    let key = load_or_create_key(data_root)?;
    let encoded = base64_encode(&key);
    let contents = format!(
        "DzyBills backup recovery key\nKeep this file offline and separate from backups.\n{encoded}\n"
    );
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&resolved)
        .map_err(|error| format!("Could not create a new recovery-key file: {error}"))?;
    std::io::Write::write_all(&mut file, contents.as_bytes())
        .map_err(|error| format!("Could not write the recovery key: {error}"))?;
    std::fs::write(data_root.join("backup-recovery-exported"), b"exported")
        .map_err(|error| format!("Could not record the recovery-key export: {error}"))?;
    Ok(resolved)
}

/// Restores the DPAPI-protected backup key from an exported recovery file.
pub(crate) fn import_recovery_key(data_root: &Path, source: &str) -> Result<(), String> {
    let raw = std::fs::read_to_string(source.trim())
        .map_err(|error| format!("Could not read the recovery key: {error}"))?;
    let encoded = raw
        .lines()
        .find(|line| line.trim().len() == 44)
        .map(str::trim)
        .ok_or_else(|| "Recovery file does not contain a key.".to_owned())?;
    let key =
        base64_decode(encoded).ok_or_else(|| "Recovery key is not valid base64.".to_owned())?;
    if key.len() != 32 {
        return Err("Recovery key has an invalid length.".to_owned());
    }
    let protected = crate::backup_crypto::protect_key(&key)?;
    std::fs::write(data_root.join("backup-key.bin"), protected)
        .map_err(|error| format!("Could not install the recovery key: {error}"))?;
    std::fs::write(data_root.join("backup-recovery-exported"), b"exported")
        .map_err(|error| format!("Could not record the recovery-key import: {error}"))?;
    Ok(())
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let value = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        out.push(TABLE[((value >> 18) & 63) as usize] as char);
        out.push(TABLE[((value >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((value >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(value & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let mut buffer = 0_u32;
    let mut bits = 0_u8;
    let mut out = Vec::new();
    for byte in text.bytes() {
        if byte == b'=' {
            break;
        }
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        buffer = (buffer << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buffer >> bits) & 0xFF) as u8);
        }
    }
    Some(out)
}

fn prune(root: &Path, retention: u32) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    let mut folders: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_dir()
                && (path.join("dzybills.sqlite").is_file()
                    || path.join("dzybills.sqlite.enc").is_file())
        })
        .collect();
    folders.sort();
    let keep = usize::try_from(retention).unwrap_or(7).max(1);
    while folders.len() > keep {
        let oldest = folders.remove(0);
        let _ = std::fs::remove_dir_all(oldest);
    }
}

/// Creates a scheduled backup when one is due.
pub(crate) fn run_scheduled_backup(
    database: &Database,
    runtime: &Runtime,
    data_root: &Path,
) -> Result<Option<PathBuf>, String> {
    if pending_restore(data_root).is_some() {
        return Ok(None);
    }
    let settings = read_settings(data_root);
    let interval_hours = match settings.schedule.as_str() {
        "daily" => 24,
        "weekly" => 24 * 7,
        _ => return Ok(None),
    };
    if let Some(latest) = latest_backup(data_root) {
        let raw = std::fs::read_to_string(latest.join("backup.json")).unwrap_or_default();
        if let Ok(manifest) = serde_json::from_str::<BackupManifest>(&raw) {
            if let Ok(created) = DateTime::parse_from_rfc3339(&manifest.created_at) {
                let elapsed = Local::now().signed_duration_since(created.with_timezone(&Local));
                if elapsed.num_hours() < interval_hours {
                    return Ok(None);
                }
            }
        }
    }
    create_backup_with_settings(database, runtime, data_root, &settings).map(Some)
}

/// Validates a folder or database file and stages it for the next start.
pub(crate) fn stage_restore(
    runtime: &Runtime,
    input: &str,
    data_root: &Path,
    current_schema: i64,
) -> Result<RestoreMarker, String> {
    let input = resolve_restore_input(input)?;
    let source_db = if input.is_dir() {
        let plain = input.join("dzybills.sqlite");
        if plain.is_file() {
            plain
        } else {
            input.join("dzybills.sqlite.enc")
        }
    } else {
        input
    };
    if !source_db.is_file() {
        return Err(format!(
            "No dzybills.sqlite or dzybills.sqlite.enc backup was found at {}.",
            source_db.display()
        ));
    }
    let encrypted = source_db
        .extension()
        .is_some_and(|extension| extension == "enc");
    if !encrypted {
        let live = data_root.join("dzybills.sqlite");
        if same_path(&source_db, &live) {
            return Err(
                "This is the live database, not a snapshot. Use Back up now, then restore that backup folder."
                    .to_owned(),
            );
        }
        for suffix in ["-wal", "-shm"] {
            let sidecar = sidecar(&source_db, suffix);
            if sidecar.exists() {
                return Err(format!(
                    "This backup has an active {} file. Use Back up now so the snapshot includes every committed transaction.",
                    sidecar.display()
                ));
            }
        }
    }
    let restore_dir = data_root.join("restore");
    if restore_dir.exists() {
        std::fs::remove_dir_all(&restore_dir)
            .map_err(|error| format!("Could not clear the previous staged restore: {error}"))?;
    }
    std::fs::create_dir_all(&restore_dir)
        .map_err(|error| format!("Could not create the restore staging folder: {error}"))?;
    let staged = restore_dir.join("dzybills.sqlite");
    if encrypted {
        let key = load_or_create_key(data_root)?;
        crate::backup_crypto::decrypt_file(&source_db, &staged, &key)?;
    } else {
        std::fs::copy(&source_db, &staged)
            .map_err(|error| format!("Could not stage the backup: {error}"))?;
    }
    let inspection = runtime
        .block_on(inspect_backup(&staged))
        .map_err(|error| format!("This file is not a usable DzyBills backup: {error}"))?;
    if inspection.schema_version > current_schema {
        let _ = std::fs::remove_dir_all(&restore_dir);
        return Err(
            "This backup was made by a newer DzyBills version; update the app before restoring."
                .to_owned(),
        );
    }
    let evidence_folder = source_db
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let evidence_files = match stage_evidence(&evidence_folder, data_root, &restore_dir) {
        Ok(count) => count,
        Err(message) => {
            let _ = std::fs::remove_dir_all(&restore_dir);
            return Err(message);
        }
    };
    let mut marker = marker_from_inspection(&source_db, &inspection);
    marker.evidence_files = evidence_files;
    write_marker(data_root, &marker)?;
    Ok(marker)
}

/// Reads the staged restore marker, if one exists.
pub(crate) fn pending_restore(data_root: &Path) -> Option<RestoreMarker> {
    let raw = std::fs::read_to_string(data_root.join("restore.json")).ok()?;
    serde_json::from_str(&raw).ok()
}

/// Removes a staged restore without touching the live database.
pub(crate) fn cancel_pending_restore(data_root: &Path) -> Result<(), String> {
    let restore_dir = data_root.join("restore");
    if restore_dir.exists() {
        std::fs::remove_dir_all(&restore_dir)
            .map_err(|error| format!("Could not remove the staged restore: {error}"))?;
    }
    match std::fs::remove_file(data_root.join("restore.json")) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("Could not remove the restore marker: {error}")),
    }
}

/// Applies a staged restore before the live database is opened.
///
/// The current database is renamed to a timestamped pre-restore file, not
/// deleted. A failed rename rolls the current file back.
pub(crate) fn apply_staged_restore(
    database_path: &Path,
    runtime: &Runtime,
) -> Result<Option<PathBuf>, String> {
    let Some(data_root) = database_path.parent() else {
        return Ok(None);
    };
    if pending_restore(data_root).is_none() {
        return Ok(None);
    }
    let staged = data_root.join("restore").join("dzybills.sqlite");
    runtime
        .block_on(inspect_backup(&staged))
        .map_err(|error| format!("Staged restore did not validate: {error}"))?;
    let staged_evidence = data_root.join("restore").join("mobile-evidence");
    let evidence_target = if staged_evidence.is_dir() {
        let target = evidence_root(data_root);
        runtime
            .block_on(dzybills_storage::retarget_mobile_evidence_paths(
                &staged, &target,
            ))
            .map_err(|error| format!("Could not prepare restored phone evidence paths: {error}"))?;
        Some(target)
    } else {
        None
    };
    runtime
        .block_on(Database::prepare_staged_restore(&staged))
        .map_err(|error| format!("Could not prepare staged database: {error}"))?;
    let (previous, moved_sidecars) = move_live_database_aside(database_path, data_root)?;
    let mut installed_evidence: Option<(PathBuf, Option<PathBuf>)> = None;
    if let Some(target) = evidence_target.as_ref() {
        match install_staged_evidence(&staged_evidence, target) {
            Ok(previous_evidence) => installed_evidence = Some((target.clone(), previous_evidence)),
            Err(error) => {
                rollback_database(database_path, previous.as_ref(), &moved_sidecars);
                return Err(error);
            }
        }
    }
    if let Err(error) = std::fs::rename(&staged, database_path) {
        if let Some((target, previous_evidence)) = installed_evidence.as_ref() {
            rollback_evidence(target, previous_evidence.as_ref(), &staged_evidence);
        }
        rollback_database(database_path, previous.as_ref(), &moved_sidecars);
        return Err(format!("Could not install the restored database: {error}"));
    }
    cancel_pending_restore(data_root)?;
    Ok(previous.filter(|previous| previous.exists()))
}

fn move_live_database_aside(
    database_path: &Path,
    data_root: &Path,
) -> Result<(Option<PathBuf>, Vec<(PathBuf, PathBuf)>), String> {
    let mut previous = None;
    let mut moved_sidecars = Vec::new();
    if database_path.exists() {
        let aside = data_root.join(format!("dzybills.sqlite.pre-restore-{}", timestamp()));
        std::fs::rename(database_path, &aside)
            .map_err(|error| format!("Could not move the current database aside: {error}"))?;
        // WAL may hold committed transactions from a previous crash. Move it with
        // the database so a failed staged rename can restore both together.
        for suffix in ["-wal", "-shm"] {
            let live = sidecar(database_path, suffix);
            if live.exists() {
                let old = sidecar(&aside, suffix);
                if let Err(error) = std::fs::rename(&live, &old) {
                    rollback_database(database_path, Some(&aside), &moved_sidecars);
                    return Err(format!(
                        "Could not move the current database journal aside: {error}"
                    ));
                }
                moved_sidecars.push((live, old));
            }
        }
        previous = Some(aside);
    }
    Ok((previous, moved_sidecars))
}

fn rollback_database(
    database_path: &Path,
    previous: Option<&PathBuf>,
    moved_sidecars: &[(PathBuf, PathBuf)],
) {
    if let Some(previous) = previous.filter(|previous| previous.exists()) {
        std::fs::rename(previous, database_path).ok();
    }
    for (live, old) in moved_sidecars.iter().rev() {
        if old.exists() {
            std::fs::rename(old, live).ok();
        }
    }
}

fn install_staged_evidence(staged: &Path, target: &Path) -> Result<Option<PathBuf>, String> {
    let Some(parent) = target.parent() else {
        return Err("Could not resolve the phone evidence folder.".to_owned());
    };
    std::fs::create_dir_all(parent)
        .map_err(|error| format!("Could not prepare the phone evidence folder: {error}"))?;
    let previous = if target.exists() {
        let aside = parent.join(format!("bills.pre-restore-{}", timestamp()));
        std::fs::rename(target, &aside)
            .map_err(|error| format!("Could not move the current phone evidence aside: {error}"))?;
        Some(aside)
    } else {
        None
    };
    if let Err(error) = std::fs::rename(staged, target) {
        if let Some(aside) = previous.as_ref() {
            std::fs::rename(aside, target).ok();
        }
        return Err(format!(
            "Could not install the restored phone evidence: {error}"
        ));
    }
    Ok(previous)
}

fn rollback_evidence(target: &Path, previous: Option<&PathBuf>, staged: &Path) {
    if target.exists() {
        std::fs::rename(target, staged).ok();
    }
    if let Some(aside) = previous.filter(|previous| previous.exists()) {
        std::fs::rename(aside, target).ok();
    }
}

/// Restarts the desktop process so a staged restore is applied at startup.
pub(crate) fn restart_app() -> Result<(), String> {
    let executable = std::env::current_exe()
        .map_err(|error| format!("Could not locate the desktop executable: {error}"))?;
    std::process::Command::new(executable)
        .spawn()
        .map_err(|error| format!("Could not restart DzyBills: {error}"))?;
    std::process::exit(0);
}

/// Opens the Windows file picker for a backup database or manifest.
#[cfg(windows)]
#[allow(unsafe_code)]
pub(crate) fn choose_restore_source() -> Result<Option<String>, String> {
    use std::os::windows::ffi::OsStringExt as _;
    use windows_sys::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST,
        OPENFILENAMEW,
    };

    let mut buffer = vec![0_u16; 1024];
    let filter: Vec<u16> = "DzyBills backups (dzybills.sqlite, dzybills.sqlite.enc, backup.json)\0*.sqlite;*.enc;backup.json\0All files (*.*)\0*.*\0\0"
        .encode_utf16()
        .collect();
    let title: Vec<u16> = "Choose a DzyBills backup\0".encode_utf16().collect();
    // SAFETY: OPENFILENAMEW is a plain C struct of integers and pointers; an
    // all-zero value is a valid initial state before lStructSize is set.
    let mut dialog: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    dialog.lStructSize = u32::try_from(std::mem::size_of::<OPENFILENAMEW>()).unwrap_or(0);
    dialog.lpstrFilter = filter.as_ptr();
    dialog.nFilterIndex = 1;
    dialog.lpstrFile = buffer.as_mut_ptr();
    dialog.nMaxFile = u32::try_from(buffer.len()).unwrap_or(0);
    dialog.lpstrTitle = title.as_ptr();
    dialog.Flags = OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
    // SAFETY: dialog references NUL-terminated UTF-16 filter/title buffers and
    // a writable path buffer that stay alive across the call.
    let confirmed = unsafe { GetOpenFileNameW(&mut dialog) } != 0;
    if !confirmed {
        return Ok(None);
    }
    let length = buffer
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(buffer.len());
    let selected = PathBuf::from(std::ffi::OsString::from_wide(&buffer[..length]));
    let resolved = if selected
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("backup.json"))
    {
        selected.parent().map(Path::to_path_buf).unwrap_or(selected)
    } else {
        selected
    };
    Ok(Some(resolved.display().to_string()))
}

/// The native picker is only available on Windows.
#[cfg(not(windows))]
pub(crate) fn choose_restore_source() -> Result<Option<String>, String> {
    Err("The file picker is only available on Windows; type the backup path.".to_owned())
}

/// Returns the newest backup folder with a database inside, if any.
pub(crate) fn latest_backup(data_root: &Path) -> Option<PathBuf> {
    let mut folders = std::fs::read_dir(data_root.join("backups"))
        .ok()?
        .flatten()
        .filter(|entry| {
            entry.path().join("dzybills.sqlite").is_file()
                || entry.path().join("dzybills.sqlite.enc").is_file()
        })
        .map(|entry| entry.path())
        .collect::<Vec<_>>();
    folders.sort();
    folders.pop()
}

fn same_path(left: &Path, right: &Path) -> bool {
    match (std::fs::canonicalize(left), std::fs::canonicalize(right)) {
        (Ok(left), Ok(right)) => left == right,
        _ => left == right,
    }
}

fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    PathBuf::from(format!("{}{suffix}", path.display()))
}

fn marker_from_inspection(source: &Path, inspection: &BackupInspection) -> RestoreMarker {
    RestoreMarker {
        source: source.display().to_string(),
        staged_at: chrono::Local::now().to_rfc3339(),
        schema_version: inspection.schema_version,
        tenant_name: inspection.tenant_name.clone(),
        branch_name: inspection.branch_name.clone(),
        invoices: inspection.invoices,
        customers: inspection.customers,
        medicines: inspection.medicines,
        evidence_files: 0,
    }
}

fn write_marker(data_root: &Path, marker: &RestoreMarker) -> Result<(), String> {
    let json = serde_json::to_string_pretty(marker)
        .map_err(|error| format!("Could not write the restore marker: {error}"))?;
    std::fs::write(data_root.join("restore.json"), json)
        .map_err(|error| format!("Could not write the restore marker: {error}"))
}

#[cfg(test)]
mod tests {
    use super::{
        BackupSettings, apply_staged_restore, cancel_pending_restore, create_backup,
        create_backup_with_settings, export_recovery_key, import_recovery_key, pending_restore,
        resolve_restore_input, run_scheduled_backup, save_settings, stage_restore,
    };
    use dzybills_domain::OnboardingDraft;
    use dzybills_storage::Database;
    use std::path::PathBuf;
    use tokio::runtime::Runtime;

    fn onboarding(name: &str) -> OnboardingDraft {
        OnboardingDraft {
            pharmacy_name: name.to_owned(),
            proprietor_name: "Owner".to_owned(),
            address: "Chennai".to_owned(),
            state: "Tamil Nadu".to_owned(),
            gstin: None,
            drug_license_number: None,
            pharmacist_name: "Dr. Priya".to_owned(),
            pharmacist_registration_number: "TN-PH-001".to_owned(),
            invoice_prefix: "B1P1".to_owned(),
            username: "owner".to_owned(),
            password: "correct-horse".to_owned(),
        }
    }

    #[test]
    fn restore_rejects_the_live_database_and_files_with_wal_sidecars() {
        let runtime = Runtime::new().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let data_root = directory.path().join("live");
        std::fs::create_dir_all(&data_root).unwrap();
        let live_path = data_root.join("dzybills.sqlite");
        let live = runtime.block_on(Database::connect(&live_path)).unwrap();
        runtime
            .block_on(live.onboard(&onboarding("Live Pharmacy")))
            .unwrap();
        let schema = runtime.block_on(live.schema_version()).unwrap();

        let error = stage_restore(
            &runtime,
            &live_path.display().to_string(),
            &data_root,
            schema,
        )
        .unwrap_err();
        assert!(error.contains("live database"), "{error}");

        let copy = directory.path().join("copy.sqlite");
        std::fs::copy(&live_path, &copy).unwrap();
        std::fs::write(
            PathBuf::from(format!("{}-wal", copy.display())),
            b"not a real wal",
        )
        .unwrap();
        let error =
            stage_restore(&runtime, &copy.display().to_string(), &data_root, schema).unwrap_err();
        assert!(error.contains("active"), "{error}");
        runtime.block_on(live.pool().close());
    }

    #[test]
    fn scheduled_backup_copies_offsite_and_prunes_older_backups() {
        let runtime = Runtime::new().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let source_path = directory.path().join("source.sqlite");
        let source = runtime.block_on(Database::connect(&source_path)).unwrap();
        runtime
            .block_on(source.onboard(&onboarding("Scheduled Pharmacy")))
            .unwrap();
        let offsite = directory.path().join("offsite");
        let settings = BackupSettings {
            schedule: "daily".to_owned(),
            retention: 1,
            offsite: offsite.display().to_string(),
            encrypt: false,
        };
        save_settings(directory.path(), &settings).unwrap();
        let first = run_scheduled_backup(&source, &runtime, directory.path())
            .unwrap()
            .expect("first scheduled backup");
        assert!(first.join("dzybills.sqlite").is_file());
        assert!(
            run_scheduled_backup(&source, &runtime, directory.path())
                .unwrap()
                .is_none()
        );
        let second =
            create_backup_with_settings(&source, &runtime, directory.path(), &settings).unwrap();
        assert!(second.is_dir());
        let backups = std::fs::read_dir(directory.path().join("backups"))
            .unwrap()
            .flatten()
            .filter(|entry| entry.path().join("backup.json").is_file())
            .count();
        let offsite_folders = std::fs::read_dir(&offsite)
            .unwrap()
            .flatten()
            .filter(|entry| entry.path().join("backup.json").is_file())
            .count();
        assert_eq!(backups, 1);
        assert_eq!(offsite_folders, 1);
        runtime.block_on(source.pool().close());
    }

    #[cfg(windows)]
    #[test]
    fn encrypted_backup_round_trips_and_never_leaves_plaintext() {
        let runtime = Runtime::new().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let source_path = directory.path().join("source.sqlite");
        let source = runtime.block_on(Database::connect(&source_path)).unwrap();
        runtime
            .block_on(source.onboard(&onboarding("Encrypted Pharmacy")))
            .unwrap();
        let upload_id = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
        let evidence_dir = directory
            .path()
            .join("mobile")
            .join("bills")
            .join(upload_id);
        std::fs::create_dir_all(&evidence_dir).unwrap();
        std::fs::write(evidence_dir.join("page-1.jpg"), b"encrypted-evidence").unwrap();
        let settings = BackupSettings {
            schedule: "manual".to_owned(),
            retention: 2,
            offsite: String::new(),
            encrypt: true,
        };
        let recovery_dir = tempfile::tempdir().unwrap();
        let recovery = recovery_dir.path().join("recovery-key.txt");
        export_recovery_key(directory.path(), &recovery.display().to_string()).unwrap();
        let backup =
            create_backup_with_settings(&source, &runtime, directory.path(), &settings).unwrap();
        assert!(!backup.join("dzybills.sqlite").exists());
        assert!(backup.join("dzybills.sqlite.enc").is_file());
        assert!(
            !backup
                .join("mobile-evidence")
                .join(upload_id)
                .join("page-1.jpg")
                .exists()
        );
        assert!(
            backup
                .join("mobile-evidence")
                .join(upload_id)
                .join("page-1.jpg.enc")
                .is_file()
        );
        std::fs::remove_file(directory.path().join("backup-key.bin")).unwrap();
        import_recovery_key(directory.path(), &recovery.display().to_string()).unwrap();
        let schema = runtime.block_on(source.schema_version()).unwrap();
        let marker = stage_restore(
            &runtime,
            &backup.display().to_string(),
            directory.path(),
            schema,
        )
        .unwrap();
        assert_eq!(marker.tenant_name.as_deref(), Some("Encrypted Pharmacy"));
        assert_eq!(marker.evidence_files, 1);
        assert!(directory.path().join("restore/dzybills.sqlite").is_file());
        assert_eq!(
            std::fs::read(
                directory
                    .path()
                    .join("restore/mobile-evidence")
                    .join(upload_id)
                    .join("page-1.jpg")
            )
            .unwrap(),
            b"encrypted-evidence"
        );
        runtime.block_on(source.pool().close());
    }

    #[test]
    fn backup_and_restore_carry_phone_evidence() {
        let runtime = Runtime::new().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let source_root = directory.path().join("source");
        std::fs::create_dir_all(&source_root).unwrap();
        let source_path = source_root.join("dzybills.sqlite");
        let source = runtime.block_on(Database::connect(&source_path)).unwrap();
        runtime
            .block_on(source.onboard(&onboarding("Evidence Pharmacy")))
            .unwrap();
        let upload_id = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
        let evidence_dir = source_root.join("mobile").join("bills").join(upload_id);
        std::fs::create_dir_all(&evidence_dir).unwrap();
        std::fs::write(evidence_dir.join("page-1.jpg"), b"jpeg-evidence").unwrap();
        std::fs::write(evidence_dir.join("notes.txt"), b"ignored").unwrap();
        let backup = create_backup(&source, &runtime, &source_root).unwrap();
        let copied = backup
            .join("mobile-evidence")
            .join(upload_id)
            .join("page-1.jpg");
        assert_eq!(std::fs::read(&copied).unwrap(), b"jpeg-evidence");
        assert!(
            !backup
                .join("mobile-evidence")
                .join(upload_id)
                .join("notes.txt")
                .exists()
        );
        let manifest: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(backup.join("backup.json")).unwrap())
                .unwrap();
        assert_eq!(manifest["evidence_files"], 1);
        let current_schema = runtime.block_on(source.schema_version()).unwrap();

        let data_root = directory.path().join("live");
        std::fs::create_dir_all(&data_root).unwrap();
        let live_path = data_root.join("dzybills.sqlite");
        let live = runtime.block_on(Database::connect(&live_path)).unwrap();
        runtime
            .block_on(live.onboard(&onboarding("Old Pharmacy")))
            .unwrap();
        runtime.block_on(live.pool().close());
        let old_upload = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
        let old_dir = data_root.join("mobile").join("bills").join(old_upload);
        std::fs::create_dir_all(&old_dir).unwrap();
        std::fs::write(old_dir.join("page-1.jpg"), b"old-evidence").unwrap();

        let marker = stage_restore(
            &runtime,
            &backup.join("backup.json").display().to_string(),
            &data_root,
            current_schema,
        )
        .unwrap();
        assert_eq!(marker.evidence_files, 1);
        assert!(
            data_root
                .join("restore/mobile-evidence")
                .join(upload_id)
                .join("page-1.jpg")
                .is_file()
        );
        let previous = apply_staged_restore(&live_path, &runtime).unwrap();
        assert!(previous.is_some());
        assert_eq!(
            std::fs::read(
                data_root
                    .join("mobile/bills")
                    .join(upload_id)
                    .join("page-1.jpg")
            )
            .unwrap(),
            b"jpeg-evidence"
        );
        assert!(!data_root.join("mobile/bills").join(old_upload).exists());
        let aside: Vec<_> = std::fs::read_dir(data_root.join("mobile"))
            .unwrap()
            .flatten()
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("bills.pre-restore-")
            })
            .collect();
        assert_eq!(aside.len(), 1);
        assert!(
            aside[0]
                .path()
                .join(old_upload)
                .join("page-1.jpg")
                .is_file()
        );
        let restored = runtime.block_on(Database::connect(&live_path)).unwrap();
        let installation = runtime.block_on(restored.installation()).unwrap().unwrap();
        assert_eq!(installation.pharmacy_name, "Evidence Pharmacy");
        runtime.block_on(restored.pool().close());
        runtime.block_on(source.pool().close());
    }

    #[test]
    fn resolve_restore_input_maps_backup_manifest_to_its_folder() {
        let directory = tempfile::tempdir().unwrap();
        let folder = directory.path().join("backup-20261217");
        std::fs::create_dir_all(&folder).unwrap();
        let manifest = folder.join("backup.json");
        std::fs::write(&manifest, b"{}").unwrap();
        assert_eq!(
            resolve_restore_input(&manifest.display().to_string()).unwrap(),
            folder
        );
        let db_file = folder.join("dzybills.sqlite");
        std::fs::write(&db_file, b"db").unwrap();
        assert_eq!(
            resolve_restore_input(&db_file.display().to_string()).unwrap(),
            db_file
        );
        assert_eq!(
            resolve_restore_input(&folder.display().to_string()).unwrap(),
            folder
        );
        assert!(resolve_restore_input("  ").is_err());
    }

    #[test]
    fn backup_and_staged_restore_replace_the_database() {
        let runtime = Runtime::new().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let source_path = directory.path().join("source.sqlite");
        let source = runtime.block_on(Database::connect(&source_path)).unwrap();
        runtime
            .block_on(source.onboard(&onboarding("Source Pharmacy")))
            .unwrap();
        let backup = create_backup(&source, &runtime, directory.path()).unwrap();
        let current_schema = runtime.block_on(source.schema_version()).unwrap();

        let data_root = directory.path().join("live");
        std::fs::create_dir_all(&data_root).unwrap();
        let live_path = data_root.join("dzybills.sqlite");
        let live = runtime.block_on(Database::connect(&live_path)).unwrap();
        runtime
            .block_on(live.onboard(&onboarding("Old Pharmacy")))
            .unwrap();
        runtime.block_on(live.pool().close());

        let marker = stage_restore(
            &runtime,
            &backup.display().to_string(),
            &data_root,
            current_schema,
        )
        .unwrap();
        assert_eq!(marker.tenant_name.as_deref(), Some("Source Pharmacy"));
        assert!(pending_restore(&data_root).is_some());

        // A busy staged database must leave the live file and marker intact for retry.
        let staged = runtime
            .block_on(Database::connect_existing(
                data_root.join("restore/dzybills.sqlite"),
            ))
            .unwrap();
        let writer = runtime
            .block_on(staged.pool().begin_with("BEGIN IMMEDIATE"))
            .unwrap();
        let error = apply_staged_restore(&live_path, &runtime).unwrap_err();
        assert!(error.contains("prepare staged database"), "{error}");
        assert!(pending_restore(&data_root).is_some());
        assert_eq!(
            runtime
                .block_on(dzybills_storage::inspect_backup(&live_path))
                .unwrap()
                .tenant_name
                .as_deref(),
            Some("Old Pharmacy")
        );
        runtime.block_on(writer.rollback()).unwrap();
        runtime.block_on(staged.pool().close());

        let previous = apply_staged_restore(&live_path, &runtime).unwrap();
        assert!(previous.is_some());
        assert!(pending_restore(&data_root).is_none());

        let restored = runtime.block_on(Database::connect(&live_path)).unwrap();
        let installation = runtime.block_on(restored.installation()).unwrap().unwrap();
        assert_eq!(installation.pharmacy_name, "Source Pharmacy");
        assert_ne!(
            runtime
                .block_on(restored.support_installation_id())
                .unwrap(),
            runtime.block_on(source.support_installation_id()).unwrap()
        );
        runtime.block_on(restored.pool().close());
        runtime.block_on(source.pool().close());
        assert!(cancel_pending_restore(&data_root).is_ok());
    }
}
