use dzybills_domain::{Permission, SyncEvent, SyncScope};
use sqlx::Row;

use crate::{Database, StorageError, current_timestamp};

/// Remote endpoint and device credentials. Intentionally does not implement
/// `Debug`. The secret is protected at rest (DPAPI on Windows); this
/// in-memory form holds the decrypted value only.
#[derive(Clone)]
pub struct RemoteSyncConfig {
    /// HTTPS origin, or HTTP on loopback for the local reference service.
    pub endpoint: String,
    /// Operator-provisioned device identity.
    pub device_id: String,
    /// High-entropy secret; never include this value in logs or UI status.
    pub secret: String,
}

impl RemoteSyncConfig {
    /// Validates an origin without URL credentials, query, fragment, or path.
    ///
    /// # Errors
    /// Returns a configuration error for unsafe origins or invalid credentials.
    pub fn validate(&self) -> Result<(), StorageError> {
        let url = reqwest::Url::parse(self.endpoint.trim())
            .map_err(|_| configuration("enter a valid HTTP(S) origin"))?;
        let loopback = matches!(
            url.host_str(),
            Some("localhost" | "127.0.0.1" | "::1" | "[::1]")
        );
        if url.host_str().is_none()
            || !(url.scheme() == "https" || (url.scheme() == "http" && loopback))
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || url.path() != "/"
        {
            return Err(configuration(
                "use an HTTPS origin; HTTP is allowed only on loopback",
            ));
        }
        if self.device_id.trim().is_empty()
            || self.device_id.len() > 200
            || !(32..=256).contains(&self.secret.len())
        {
            return Err(configuration(
                "device ID is required and the secret must be 32 to 256 bytes",
            ));
        }
        Ok(())
    }
}

/// Saved settings and progress for one local terminal.
#[derive(Clone)]
pub struct RemoteSyncSettings {
    /// Credentials and remote origin.
    pub config: RemoteSyncConfig,
    /// Local scope to request from the authentication endpoint.
    pub scope: SyncScope,
    /// Last durably handled remote cursor for this endpoint and device.
    pub cursor: i64,
    /// Last network or apply failure, excluding credentials and response bodies.
    pub last_error: Option<String>,
}

impl Database {
    /// Stores credentials for the active terminal, requiring Sync permission.
    /// Endpoint or device changes reset the endpoint-specific pull cursor.
    ///
    /// # Errors
    /// Returns a permission, configuration, or database error.
    pub async fn save_remote_sync_config(
        &self,
        config: &RemoteSyncConfig,
        actor: Option<&str>,
    ) -> Result<(), StorageError> {
        self.require_permission(actor, Permission::Sync).await?;
        config.validate()?;
        let scope = self.remote_scope().await?;
        let url = reqwest::Url::parse(config.endpoint.trim())
            .map_err(|_| configuration("invalid origin"))?;
        let endpoint = url.as_str().trim_end_matches('/');
        let stored_secret = crate::secret_store::protect_secret(&config.secret)?;
        sqlx::query("INSERT INTO remote_sync_settings
            (tenant_id, branch_id, terminal_id, endpoint, device_id, device_secret, updated_at)
            VALUES (?, ?, ?, ?, ?, ?, ?)
            ON CONFLICT(tenant_id, branch_id, terminal_id) DO UPDATE SET
              pull_cursor = CASE WHEN remote_sync_settings.endpoint = excluded.endpoint
                AND remote_sync_settings.device_id = excluded.device_id THEN remote_sync_settings.pull_cursor ELSE 0 END,
              endpoint = excluded.endpoint, device_id = excluded.device_id, device_secret = excluded.device_secret,
              last_error = NULL, updated_at = excluded.updated_at")
            .bind(&scope.tenant_id).bind(&scope.branch_id).bind(&scope.terminal_id)
            .bind(endpoint).bind(config.device_id.trim()).bind(&stored_secret).bind(current_timestamp()?)
            .execute(&self.pool).await?;
        Ok(())
    }

    /// Loads credentials and progress for the active terminal.
    /// Credentials are available only with Sync permission, including reads.
    ///
    /// # Errors
    /// Returns a permission or database error.
    pub async fn remote_sync_settings(
        &self,
        actor: Option<&str>,
    ) -> Result<Option<RemoteSyncSettings>, StorageError> {
        self.require_permission(actor, Permission::Sync).await?;
        let scope = self.remote_scope().await?;
        let row = sqlx::query("SELECT endpoint, device_id, device_secret, pull_cursor, last_error FROM remote_sync_settings
            WHERE tenant_id = ? AND branch_id = ? AND terminal_id = ?")
            .bind(&scope.tenant_id).bind(&scope.branch_id).bind(&scope.terminal_id).fetch_optional(&self.pool).await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let stored_secret: String = row.try_get("device_secret")?;
        Ok(Some(RemoteSyncSettings {
            config: RemoteSyncConfig {
                endpoint: row.try_get("endpoint")?,
                device_id: row.try_get("device_id")?,
                secret: crate::secret_store::unprotect_secret(&stored_secret)?,
            },
            scope,
            cursor: row.try_get("pull_cursor")?,
            last_error: row.try_get("last_error")?,
        }))
    }

    /// Records monotonic pull progress or an error against the worker's original
    /// settings. Rejects stale workers after an endpoint or credential change.
    ///
    /// # Errors
    /// Returns a permission, configuration, or database error.
    pub async fn record_remote_sync_result(
        &self,
        settings: &RemoteSyncSettings,
        cursor: i64,
        error: Option<&str>,
        actor: Option<&str>,
    ) -> Result<(), StorageError> {
        self.require_permission(actor, Permission::Sync).await?;
        if cursor < 0 {
            return Err(dzybills_domain::SyncError::InvalidCursor.into());
        }
        // The stored secret is protected at rest (DPAPI blobs are not
        // equality-stable), so compare the decrypted values here instead
        // of matching the secret column in SQL.
        let stored_secret: Option<String> = sqlx::query_scalar(
            "SELECT device_secret FROM remote_sync_settings
             WHERE tenant_id = ? AND branch_id = ? AND terminal_id = ? AND endpoint = ? AND device_id = ?",
        )
        .bind(&settings.scope.tenant_id)
        .bind(&settings.scope.branch_id)
        .bind(&settings.scope.terminal_id)
        .bind(&settings.config.endpoint)
        .bind(&settings.config.device_id)
        .fetch_optional(&self.pool)
        .await?;
        let matches = stored_secret
            .as_deref()
            .map(crate::secret_store::unprotect_secret)
            .transpose()?
            .as_deref()
            == Some(settings.config.secret.as_str());
        if !matches {
            return Err(configuration("settings changed; refresh and retry"));
        }
        let changed = sqlx::query("UPDATE remote_sync_settings SET pull_cursor = MAX(pull_cursor, ?), last_error = ?, updated_at = ?
            WHERE tenant_id = ? AND branch_id = ? AND terminal_id = ? AND endpoint = ? AND device_id = ?")
            .bind(cursor).bind(error).bind(current_timestamp()?).bind(&settings.scope.tenant_id)
            .bind(&settings.scope.branch_id).bind(&settings.scope.terminal_id).bind(&settings.config.endpoint)
            .bind(&settings.config.device_id).execute(&self.pool).await?;
        if changed.rows_affected() == 0 {
            return Err(configuration("settings changed; refresh and retry"));
        }
        Ok(())
    }

    pub(crate) async fn remote_pending(
        &self,
        scope: &SyncScope,
        actor: &str,
    ) -> Result<Vec<SyncEvent>, StorageError> {
        self.require_permission(Some(actor), Permission::Sync)
            .await?;
        let rows = sqlx::query(
            "SELECT * FROM sync_outbox WHERE tenant_id = ? AND branch_id = ? AND terminal_id = ?
            AND status IN ('pending', 'failed') ORDER BY created_at, event_id LIMIT 100",
        )
        .bind(&scope.tenant_id)
        .bind(&scope.branch_id)
        .bind(&scope.terminal_id)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(crate::sync::sync_event_from_row).collect()
    }

    async fn remote_scope(&self) -> Result<SyncScope, StorageError> {
        let context = self.branch_context().await?;
        Ok(SyncScope {
            tenant_id: context.tenant_id,
            branch_id: context.branch_id,
            terminal_id: context
                .terminal_id
                .ok_or_else(|| configuration("register a terminal for this branch"))?,
        })
    }
}

fn configuration(message: &str) -> StorageError {
    StorageError::RemoteConfiguration(message.to_owned())
}

#[cfg(test)]
mod tests {
    use sqlx::Row;

    use super::{Database, RemoteSyncConfig};
    use crate::OnboardingDraft;

    fn config(secret: &str) -> RemoteSyncConfig {
        RemoteSyncConfig {
            endpoint: "http://127.0.0.1:8787".to_owned(),
            device_id: "device-1".to_owned(),
            secret: secret.to_owned(),
        }
    }

    async fn configured_database() -> (tempfile::TempDir, Database) {
        let directory = tempfile::tempdir().unwrap();
        let database = Database::connect(directory.path().join("test.sqlite"))
            .await
            .unwrap();
        database
            .onboard(&OnboardingDraft {
                pharmacy_name: "Dzy Pharmacy".to_owned(),
                proprietor_name: "Kumar".to_owned(),
                address: "Chennai".to_owned(),
                state: "Tamil Nadu".to_owned(),
                gstin: Some("33ABCDE1234F1Z5".to_owned()),
                drug_license_number: Some("TN-12345".to_owned()),
                pharmacist_name: "Dr. Priya".to_owned(),
                pharmacist_registration_number: "TN-PH-001".to_owned(),
                invoice_prefix: "B1P1".to_owned(),
                username: "owner".to_owned(),
                password: "correct-horse".to_owned(),
            })
            .await
            .unwrap();
        (directory, database)
    }

    #[tokio::test]
    async fn device_secret_is_protected_at_rest_and_legacy_plaintext_loads() {
        let (_directory, database) = configured_database().await;
        let secret = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        database
            .save_remote_sync_config(&config(secret), None)
            .await
            .unwrap();

        let loaded = database.remote_sync_settings(None).await.unwrap().unwrap();
        assert_eq!(loaded.config.secret, secret);

        let stored: String = sqlx::query("SELECT device_secret FROM remote_sync_settings")
            .fetch_one(database.pool())
            .await
            .unwrap()
            .try_get("device_secret")
            .unwrap();
        assert!(
            !stored.contains(secret),
            "stored secret must not embed plaintext"
        );
        #[cfg(windows)]
        assert!(stored.starts_with("dpapi:v1:"), "{stored}");

        // Simulate a pre-protection row: load still works, and the next
        // save re-protects it.
        sqlx::query("UPDATE remote_sync_settings SET device_secret = ?")
            .bind(secret)
            .execute(database.pool())
            .await
            .unwrap();
        let legacy = database.remote_sync_settings(None).await.unwrap().unwrap();
        assert_eq!(legacy.config.secret, secret);
        database
            .save_remote_sync_config(&config(secret), None)
            .await
            .unwrap();
        let restored: String = sqlx::query("SELECT device_secret FROM remote_sync_settings")
            .fetch_one(database.pool())
            .await
            .unwrap()
            .try_get("device_secret")
            .unwrap();
        assert!(!restored.contains(secret));
    }
}
