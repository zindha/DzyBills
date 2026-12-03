use dzybills_domain::{Permission, SyncEvent, SyncScope};
use sqlx::Row;

use crate::{Database, StorageError, current_timestamp};

/// Remote endpoint and device credentials. Intentionally does not implement
/// `Debug` because the reference SQLite settings contain a plaintext secret.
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
        sqlx::query("INSERT INTO remote_sync_settings
            (tenant_id, branch_id, terminal_id, endpoint, device_id, device_secret, updated_at)
            VALUES (?, ?, ?, ?, ?, ?, ?)
            ON CONFLICT(tenant_id, branch_id, terminal_id) DO UPDATE SET
              pull_cursor = CASE WHEN remote_sync_settings.endpoint = excluded.endpoint
                AND remote_sync_settings.device_id = excluded.device_id THEN remote_sync_settings.pull_cursor ELSE 0 END,
              endpoint = excluded.endpoint, device_id = excluded.device_id, device_secret = excluded.device_secret,
              last_error = NULL, updated_at = excluded.updated_at")
            .bind(&scope.tenant_id).bind(&scope.branch_id).bind(&scope.terminal_id)
            .bind(endpoint).bind(config.device_id.trim()).bind(&config.secret).bind(current_timestamp()?)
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
        row.map(|row| {
            Ok(RemoteSyncSettings {
                config: RemoteSyncConfig {
                    endpoint: row.try_get("endpoint")?,
                    device_id: row.try_get("device_id")?,
                    secret: row.try_get("device_secret")?,
                },
                scope,
                cursor: row.try_get("pull_cursor")?,
                last_error: row.try_get("last_error")?,
            })
        })
        .transpose()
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
        let changed = sqlx::query("UPDATE remote_sync_settings SET pull_cursor = MAX(pull_cursor, ?), last_error = ?, updated_at = ?
            WHERE tenant_id = ? AND branch_id = ? AND terminal_id = ? AND endpoint = ? AND device_id = ? AND device_secret = ?")
            .bind(cursor).bind(error).bind(current_timestamp()?).bind(&settings.scope.tenant_id)
            .bind(&settings.scope.branch_id).bind(&settings.scope.terminal_id).bind(&settings.config.endpoint)
            .bind(&settings.config.device_id).bind(&settings.config.secret).execute(&self.pool).await?;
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
