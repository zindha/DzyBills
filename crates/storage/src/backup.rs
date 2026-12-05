//! Consistent local database snapshots and read-only backup inspection.

use std::path::Path;

use sqlx::Row;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};

use super::{Database, StorageError};

/// Summary of a backup database before it is staged for restore.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupInspection {
    /// Highest applied migration version, or zero for an older unversioned file.
    pub schema_version: i64,
    /// Optional tenant identity.
    pub tenant_id: Option<String>,
    /// Optional pharmacy trading name.
    pub tenant_name: Option<String>,
    /// Optional active branch name.
    pub branch_name: Option<String>,
    /// Number of invoice rows.
    pub invoices: i64,
    /// Number of customer rows.
    pub customers: i64,
    /// Number of medicine rows.
    pub medicines: i64,
}

impl Database {
    /// Writes a consistent snapshot of the live database to a new file.
    ///
    /// `VACUUM INTO` captures WAL-backed changes without stopping the app. The
    /// target file must not already exist.
    ///
    /// # Errors
    ///
    /// Returns a database error when the snapshot cannot be written, including a
    /// busy/locked database or an existing target path.
    pub async fn backup_to(&self, path: &Path) -> Result<(), StorageError> {
        let escaped = path.to_string_lossy().replace('\'', "''");
        sqlx::query(&format!("VACUUM INTO '{escaped}'"))
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Returns the highest applied migration version in the live database.
    ///
    /// # Errors
    ///
    /// Returns a database error when the migration table cannot be read.
    pub async fn schema_version(&self) -> Result<i64, StorageError> {
        Ok(
            sqlx::query_scalar("SELECT COALESCE(MAX(version), 0) FROM _sqlx_migrations")
                .fetch_one(&self.pool)
                .await?,
        )
    }
}

/// Opens a backup read-only and validates its integrity and core tables.
///
/// # Errors
///
/// Returns [`StorageError::Backup`] for a missing file, failed integrity check,
/// or absent core table, or a database error when the file cannot be opened.
pub async fn inspect_backup(path: &Path) -> Result<BackupInspection, StorageError> {
    if !path.is_file() {
        return Err(StorageError::Backup(
            "backup database file not found".to_owned(),
        ));
    }
    let options = SqliteConnectOptions::new()
        .filename(path)
        .read_only(true)
        .foreign_keys(true);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await?;

    let integrity: String = sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_one(&pool)
        .await?;
    if !integrity.eq_ignore_ascii_case("ok") {
        return Err(StorageError::Backup(format!(
            "integrity check failed: {integrity}"
        )));
    }
    for table in ["tenants", "branches", "medicines", "invoices", "users"] {
        let exists: Option<String> =
            sqlx::query_scalar("SELECT name FROM sqlite_master WHERE type = 'table' AND name = ?")
                .bind(table)
                .fetch_optional(&pool)
                .await?;
        if exists.is_none() {
            return Err(StorageError::Backup(format!(
                "backup is missing the {table} table"
            )));
        }
    }

    let schema_version: i64 =
        sqlx::query_scalar("SELECT COALESCE(MAX(version), 0) FROM _sqlx_migrations")
            .fetch_one(&pool)
            .await
            .unwrap_or(0);
    let identity = sqlx::query(
        "SELECT t.id AS tenant_id, t.name AS tenant_name, b.name AS branch_name
         FROM tenants t LEFT JOIN branches b ON b.tenant_id = t.id
         ORDER BY b.id LIMIT 1",
    )
    .fetch_optional(&pool)
    .await?;
    let (tenant_id, tenant_name, branch_name) = identity.map_or((None, None, None), |row| {
        (
            row.try_get("tenant_id").ok(),
            row.try_get("tenant_name").ok(),
            row.try_get("branch_name").ok(),
        )
    });
    let invoices: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM invoices")
        .fetch_one(&pool)
        .await
        .unwrap_or(0);
    let customers: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM customers")
        .fetch_one(&pool)
        .await
        .unwrap_or(0);
    let medicines: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM medicines")
        .fetch_one(&pool)
        .await
        .unwrap_or(0);
    pool.close().await;

    Ok(BackupInspection {
        schema_version,
        tenant_id,
        tenant_name,
        branch_name,
        invoices,
        customers,
        medicines,
    })
}

#[cfg(test)]
mod tests {
    use super::{Database, inspect_backup};
    use dzybills_domain::OnboardingDraft;

    fn onboarding() -> OnboardingDraft {
        OnboardingDraft {
            pharmacy_name: "Backup Pharmacy".to_owned(),
            proprietor_name: "Owner".to_owned(),
            address: "Chennai".to_owned(),
            state: "Tamil Nadu".to_owned(),
            gstin: Some("33ABCDE1234F1Z5".to_owned()),
            drug_license_number: Some("TN-12345".to_owned()),
            pharmacist_name: "Dr. Priya".to_owned(),
            pharmacist_registration_number: "TN-PH-001".to_owned(),
            invoice_prefix: "B1P1".to_owned(),
            username: "owner".to_owned(),
            password: "correct-horse".to_owned(),
        }
    }

    #[tokio::test]
    async fn a_vacuum_snapshot_is_readable_and_reports_identity() {
        let directory = tempfile::tempdir().unwrap();
        let database = Database::connect(directory.path().join("live.sqlite"))
            .await
            .unwrap();
        database.onboard(&onboarding()).await.unwrap();
        let backup = directory.path().join("snapshot.sqlite");
        database.backup_to(&backup).await.unwrap();

        let inspection = inspect_backup(&backup).await.unwrap();
        assert_eq!(inspection.tenant_name.as_deref(), Some("Backup Pharmacy"));
        assert!(inspection.branch_name.is_some());
        assert!(inspection.schema_version > 0);
        assert_eq!(inspection.invoices, 0);
        assert_eq!(inspection.customers, 0);
        assert_eq!(inspection.medicines, 0);
    }

    #[tokio::test]
    async fn a_non_database_file_is_rejected() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("not-a-backup.sqlite");
        std::fs::write(&path, b"not sqlite").unwrap();
        assert!(inspect_backup(&path).await.is_err());
    }
}
