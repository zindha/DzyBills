//! Local database backup snapshots, staged restore, and restart handoff.

use std::path::{Path, PathBuf};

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
}

fn timestamp() -> String {
    chrono::Local::now().format("%Y%m%d-%H%M%S").to_string()
}

/// Writes a consistent snapshot and a manifest into a new timestamped folder.
pub(crate) fn create_backup(
    database: &Database,
    runtime: &Runtime,
    data_root: &Path,
) -> Result<PathBuf, String> {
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
    let target = folder.join("dzybills.sqlite");
    runtime
        .block_on(database.backup_to(&target))
        .map_err(|error| format!("Could not write the database snapshot: {error}"))?;
    let inspection = runtime
        .block_on(inspect_backup(&target))
        .map_err(|error| format!("The snapshot did not validate: {error}"))?;
    let manifest = BackupManifest {
        format: 1,
        created_at: chrono::Local::now().to_rfc3339(),
        schema_version: inspection.schema_version,
        tenant_name: inspection.tenant_name,
        branch_name: inspection.branch_name,
        invoices: inspection.invoices,
        customers: inspection.customers,
        medicines: inspection.medicines,
    };
    let json = serde_json::to_string_pretty(&manifest)
        .map_err(|error| format!("Could not write the backup manifest: {error}"))?;
    std::fs::write(folder.join("backup.json"), json)
        .map_err(|error| format!("Could not write the backup manifest: {error}"))?;
    Ok(folder)
}

/// Validates a folder or database file and stages it for the next start.
pub(crate) fn stage_restore(
    runtime: &Runtime,
    input: &str,
    data_root: &Path,
    current_schema: i64,
) -> Result<RestoreMarker, String> {
    let input = PathBuf::from(input.trim());
    if input.as_os_str().is_empty() {
        return Err("Choose a backup folder or dzybills.sqlite file.".to_owned());
    }
    let source_db = if input.is_dir() {
        input.join("dzybills.sqlite")
    } else {
        input
    };
    if !source_db.is_file() {
        return Err(format!(
            "No dzybills.sqlite backup was found at {}.",
            source_db.display()
        ));
    }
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
    let inspection = runtime
        .block_on(inspect_backup(&source_db))
        .map_err(|error| format!("This file is not a usable DzyBills backup: {error}"))?;
    if inspection.schema_version > current_schema {
        return Err(
            "This backup was made by a newer DzyBills version; update the app before restoring."
                .to_owned(),
        );
    }
    let restore_dir = data_root.join("restore");
    if restore_dir.exists() {
        std::fs::remove_dir_all(&restore_dir)
            .map_err(|error| format!("Could not clear the previous staged restore: {error}"))?;
    }
    std::fs::create_dir_all(&restore_dir)
        .map_err(|error| format!("Could not create the restore staging folder: {error}"))?;
    let staged = restore_dir.join("dzybills.sqlite");
    std::fs::copy(&source_db, &staged)
        .map_err(|error| format!("Could not stage the backup: {error}"))?;
    let marker = marker_from_inspection(&source_db, &inspection);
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
                    for (from, to) in moved_sidecars.iter().rev() {
                        std::fs::rename(to, from).ok();
                    }
                    std::fs::rename(&aside, database_path).ok();
                    return Err(format!(
                        "Could not move the current database journal aside: {error}"
                    ));
                }
                moved_sidecars.push((live, old));
            }
        }
        previous = Some(aside);
    }
    if let Err(error) = std::fs::rename(&staged, database_path) {
        if let Some(previous) = previous.as_ref().filter(|previous| previous.exists()) {
            std::fs::rename(previous, database_path).ok();
        }
        for (live, old) in moved_sidecars.iter().rev() {
            if old.exists() {
                std::fs::rename(old, live).ok();
            }
        }
        return Err(format!("Could not install the restored database: {error}"));
    }
    cancel_pending_restore(data_root)?;
    Ok(previous.filter(|previous| previous.exists()))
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

/// Returns the newest backup folder with a database inside, if any.
pub(crate) fn latest_backup(data_root: &Path) -> Option<PathBuf> {
    let mut folders = std::fs::read_dir(data_root.join("backups"))
        .ok()?
        .flatten()
        .filter(|entry| entry.path().join("dzybills.sqlite").is_file())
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
        apply_staged_restore, cancel_pending_restore, create_backup, pending_restore, stage_restore,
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
        let previous = apply_staged_restore(&live_path, &runtime).unwrap();
        assert!(previous.is_some());
        assert!(pending_restore(&data_root).is_none());

        let restored = runtime.block_on(Database::connect(&live_path)).unwrap();
        let installation = runtime.block_on(restored.installation()).unwrap().unwrap();
        assert_eq!(installation.pharmacy_name, "Source Pharmacy");
        runtime.block_on(restored.pool().close());
        runtime.block_on(source.pool().close());
        assert!(cancel_pending_restore(&data_root).is_ok());
    }
}
