//! Consistent local database snapshots and read-only backup inspection.

use std::path::Path;

use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{Connection, Row, SqliteConnection};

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
    /// Migrates an inspected, disposable staged copy and revokes recovery state.
    /// Call after all other staged writes, before moving the main file alone.
    ///
    /// # Errors
    /// Returns an error if the file cannot be isolated from its WAL, migrated,
    /// reset or closed. Leave the live installation untouched on any error.
    pub async fn prepare_staged_restore(path: &Path) -> Result<(), StorageError> {
        let options = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(false)
            .foreign_keys(true)
            .busy_timeout(std::time::Duration::ZERO);
        let mut connection = SqliteConnection::connect_with(&options).await?;
        let result = prepare_database(&mut connection).await;
        connection.close().await?;
        result
    }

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

async fn prepare_database(connection: &mut SqliteConnection) -> Result<(), StorageError> {
    // Leaving WAL mode requires an exclusive checkpoint. Keep all subsequent
    // writes in the main file, including migrations and the new installation ID.
    let mode: String = sqlx::query_scalar("PRAGMA journal_mode = DELETE")
        .fetch_one(&mut *connection)
        .await?;
    if !mode.eq_ignore_ascii_case("delete") {
        return Err(StorageError::Backup(
            "could not leave staged WAL mode".to_owned(),
        ));
    }

    let mut tx = connection.begin().await?;
    super::MIGRATOR.run_direct(&mut *tx).await?;
    sqlx::raw_sql(
        "DELETE FROM recovery_pending;
         DELETE FROM recovery_backup_codes;
         DELETE FROM recovery_factors;
         DELETE FROM recovery_attempts;
         DELETE FROM support_requests;
         DELETE FROM support_consumed;
         DELETE FROM support_enrollments;",
    )
    .execute(&mut *tx)
    .await?;
    let rotated = sqlx::query(
        "UPDATE support_installation SET installation_id = lower(hex(randomblob(16))) WHERE singleton = 1",
    )
    .execute(&mut *tx)
    .await?;
    if rotated.rows_affected() != 1 {
        return Err(StorageError::Backup(
            "missing support installation".to_owned(),
        ));
    }
    tx.commit().await?;
    Ok(())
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

    async fn business_rows(db: &Database) -> (String, String, String, String, String) {
        sqlx::query_as(
            "SELECT u.id, u.password_hash, t.id, r.role_id, c.name FROM users u
            JOIN tenants t ON t.id = u.tenant_id JOIN user_roles r ON r.user_id = u.id
            JOIN customers c ON c.tenant_id = t.id WHERE u.username = 'owner'",
        )
        .fetch_one(db.pool())
        .await
        .unwrap()
    }

    async fn seed_shop(db: &Database) {
        db.onboard(&onboarding()).await.unwrap();
        sqlx::query("INSERT INTO customers (id, tenant_id, branch_id, name, phone, is_active, created_at, updated_at)
                     SELECT 'customer', tenant_id, branch_id, 'Sample Customer', '', 1, 1, 1 FROM users")
            .execute(db.pool()).await.unwrap();
    }

    async fn seed_recovery(db: &Database) {
        sqlx::raw_sql("INSERT INTO recovery_pending SELECT id, X'01', 123 FROM users;
            INSERT INTO recovery_factors SELECT id, X'02', 1 FROM users;
            INSERT INTO recovery_backup_codes SELECT id, 0, 'sample-hash' FROM users;
            INSERT INTO recovery_attempts VALUES ('global', 1, 1);
            INSERT INTO support_enrollments SELECT tenant_id, 'key', installation_id, zeroblob(32), id, 1
                FROM users CROSS JOIN support_installation;
            INSERT INTO support_requests SELECT 'pending', tenant_id, 'key', X'03', 123 FROM users;
            INSERT INTO support_consumed VALUES ('approval', 'prior', 1);")
            .execute(db.pool()).await.unwrap();
    }

    async fn assert_recovery_rows(db: &Database, count: i64) {
        for table in [
            "recovery_pending",
            "recovery_factors",
            "recovery_backup_codes",
            "recovery_attempts",
            "support_enrollments",
            "support_requests",
            "support_consumed",
        ] {
            let rows: i64 = sqlx::query_scalar(&format!("SELECT count(*) FROM {table}"))
                .fetch_one(db.pool())
                .await
                .unwrap();
            assert_eq!(rows, count, "{table}");
        }
    }

    async fn installation(db: &Database) -> String {
        sqlx::query_scalar("SELECT installation_id FROM support_installation WHERE singleton = 1")
            .fetch_one(db.pool())
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn restore_revokes_recovery_only_on_the_staged_copy() {
        let dir = tempfile::tempdir().unwrap();
        let source = Database::connect(dir.path().join("source.sqlite"))
            .await
            .unwrap();
        seed_shop(&source).await;
        seed_recovery(&source).await;
        let staged = dir.path().join("staged.sqlite");
        source.backup_to(&staged).await.unwrap();
        Database::prepare_staged_restore(&staged).await.unwrap();
        let restored = Database::connect_existing(&staged).await.unwrap();
        assert_recovery_rows(&restored, 0).await;
        assert_recovery_rows(&source, 1).await;
        assert_ne!(installation(&restored).await, installation(&source).await);
        assert_eq!(business_rows(&restored).await, business_rows(&source).await);
        restored
            .authenticate("owner", "correct-horse")
            .await
            .unwrap();
    }

    async fn legacy_shop(dir: &tempfile::TempDir) -> Database {
        let pool = super::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                super::SqliteConnectOptions::new()
                    .filename(dir.path().join("old.sqlite"))
                    .create_if_missing(true),
            )
            .await
            .unwrap();
        let mut legacy = sqlx::migrate!("./migrations");
        legacy.migrations.to_mut().retain(|m| m.version <= 50);
        legacy.run(&pool).await.unwrap();
        let source = Database {
            pool,
            pinned_context: None,
        };
        seed_shop(&source).await;
        source
    }

    #[tokio::test]
    async fn failed_restore_migration_keeps_the_original_schema() {
        let dir = tempfile::tempdir().unwrap();
        let source = legacy_shop(&dir).await;
        // Conflict in migration 52 after migration 51 has already run.
        sqlx::query("CREATE TABLE support_installation (legacy TEXT)")
            .execute(source.pool())
            .await
            .unwrap();
        let staged = dir.path().join("staged.sqlite");
        source.backup_to(&staged).await.unwrap();
        assert!(matches!(
            Database::prepare_staged_restore(&staged).await,
            Err(crate::StorageError::Migration(_))
        ));
        assert_eq!(inspect_backup(&staged).await.unwrap().schema_version, 50);
    }

    #[tokio::test]
    async fn restore_migrates_a_pre_recovery_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let source = legacy_shop(&dir).await;
        let staged = dir.path().join("staged.sqlite");
        source.backup_to(&staged).await.unwrap();
        assert_eq!(inspect_backup(&staged).await.unwrap().schema_version, 50);
        Database::prepare_staged_restore(&staged).await.unwrap();
        assert!(inspect_backup(&staged).await.unwrap().schema_version >= 52);
        let restored = Database::connect_existing(&staged).await.unwrap();
        assert_eq!(business_rows(&restored).await, business_rows(&source).await);
        assert_recovery_rows(&restored, 0).await;
        assert_eq!(installation(&restored).await.len(), 32);
    }

    #[tokio::test]
    async fn restore_rejects_busy_wal_and_makes_the_main_file_self_contained() {
        let dir = tempfile::tempdir().unwrap();
        let staged = dir.path().join("staged.sqlite");
        let db = Database::connect(&staged).await.unwrap();
        seed_shop(&db).await;
        seed_recovery(&db).await;
        let old_id = installation(&db).await;
        let writer = db.pool().begin_with("BEGIN IMMEDIATE").await.unwrap();
        assert!(Database::prepare_staged_restore(&staged).await.is_err());
        writer.rollback().await.unwrap();
        db.pool().close().await;

        Database::prepare_staged_restore(&staged).await.unwrap();
        let installed = dir.path().join("installed.sqlite");
        std::fs::rename(staged, &installed).unwrap();
        let restored = Database::connect_existing(installed).await.unwrap();
        assert_ne!(installation(&restored).await, old_id);
        assert_recovery_rows(&restored, 0).await;
    }

    #[tokio::test]
    async fn interrupted_restore_rolls_back_recovery_deletes() {
        let dir = tempfile::tempdir().unwrap();
        let source = Database::connect(dir.path().join("source.sqlite"))
            .await
            .unwrap();
        seed_shop(&source).await;
        seed_recovery(&source).await;
        sqlx::query(
            "CREATE TRIGGER interrupt BEFORE UPDATE ON support_installation
                     BEGIN SELECT RAISE(ABORT, 'restore interrupted'); END",
        )
        .execute(source.pool())
        .await
        .unwrap();
        let staged = dir.path().join("staged.sqlite");
        source.backup_to(&staged).await.unwrap();
        assert!(
            Database::prepare_staged_restore(&staged)
                .await
                .unwrap_err()
                .to_string()
                .contains("restore interrupted")
        );
        let rolled_back = Database::connect_existing(&staged).await.unwrap();
        assert_recovery_rows(&rolled_back, 1).await;
        assert_eq!(
            installation(&rolled_back).await,
            installation(&source).await
        );
        assert_eq!(
            business_rows(&rolled_back).await,
            business_rows(&source).await
        );
    }
}
