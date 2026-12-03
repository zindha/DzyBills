use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use dzybills_domain::{DeviceCredentials, SyncScope, TokenResponse};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use sqlx::Row;
use uuid::Uuid;

use crate::{CloudError, CloudStore, invalid};

const SESSION_SECONDS: i64 = 3600;

impl CloudStore {
    /// Registers a device using an operator-provided high-entropy secret.
    /// There is deliberately no public registration HTTP route.
    /// Secrets must be 32 to 256 bytes; only a salted HMAC digest is stored.
    ///
    /// # Errors
    /// Returns validation or database errors, including duplicate device IDs.
    pub async fn provision_device(
        &self,
        credentials: &DeviceCredentials,
    ) -> Result<(), CloudError> {
        for field in [
            &credentials.device_id,
            &credentials.scope.tenant_id,
            &credentials.scope.branch_id,
            &credentials.scope.terminal_id,
        ] {
            if field.trim().is_empty() || field.len() > 200 {
                return Err(invalid("device scope identity"));
            }
        }
        if !(32..=256).contains(&credentials.secret.len()) {
            return Err(invalid("device secret must be 32 to 256 bytes"));
        }
        let salt = Uuid::new_v4().to_string();
        let hash = secret_mac(&salt, &credentials.secret)?
            .finalize()
            .into_bytes()
            .to_vec();
        sqlx::query("INSERT INTO cloud_devices (device_id, tenant_id, branch_id, terminal_id, secret_salt, secret_hash) VALUES (?, ?, ?, ?, ?, ?)")
            .bind(&credentials.device_id).bind(&credentials.scope.tenant_id).bind(&credentials.scope.branch_id)
            .bind(&credentials.scope.terminal_id).bind(salt).bind(hash).execute(&self.pool).await?;
        Ok(())
    }

    /// Exchanges valid device credentials for a short-lived opaque bearer token.
    /// `now` is Unix seconds, supplied by the HTTP clock or deterministically by tests.
    ///
    /// # Errors
    /// Returns unauthorized for bad credentials, forbidden for mismatched scope,
    /// or an error if the session cannot be persisted.
    pub async fn issue_token(
        &self,
        credentials: &DeviceCredentials,
        now: i64,
    ) -> Result<TokenResponse, CloudError> {
        if credentials.device_id.len() > 200 || credentials.secret.len() > 256 {
            return Err(CloudError::Unauthorized);
        }
        let row = sqlx::query("SELECT tenant_id, branch_id, terminal_id, secret_salt, secret_hash FROM cloud_devices WHERE device_id = ? AND is_active = 1")
            .bind(&credentials.device_id).fetch_optional(&self.pool).await?.ok_or(CloudError::Unauthorized)?;
        let salt: String = row.try_get("secret_salt")?;
        let hash: Vec<u8> = row.try_get("secret_hash")?;
        secret_mac(&salt, &credentials.secret)?
            .verify_slice(&hash)
            .map_err(|_| CloudError::Unauthorized)?;
        if scope_from_row(&row)? != credentials.scope {
            return Err(CloudError::Forbidden);
        }
        let expires_at = now
            .checked_add(SESSION_SECONDS)
            .filter(|_| now >= 0)
            .ok_or_else(|| invalid("session timestamp"))?;
        // Two independently generated UUIDs supply 244 random bits. Token hashes
        // are safe for indexed lookup; plaintext tokens only leave in the response.
        let mut random = Vec::with_capacity(32);
        random.extend_from_slice(Uuid::new_v4().as_bytes());
        random.extend_from_slice(Uuid::new_v4().as_bytes());
        let token = URL_SAFE_NO_PAD.encode(random);
        let mut transaction = self.pool.begin().await?;
        sqlx::query("DELETE FROM cloud_sessions WHERE expires_at <= ?")
            .bind(now)
            .execute(&mut *transaction)
            .await?;
        sqlx::query("INSERT INTO cloud_sessions (token_hash, device_id, tenant_id, branch_id, terminal_id, expires_at) VALUES (?, ?, ?, ?, ?, ?)")
            .bind(Sha256::digest(token.as_bytes()).to_vec()).bind(&credentials.device_id)
            .bind(&credentials.scope.tenant_id).bind(&credentials.scope.branch_id)
            .bind(&credentials.scope.terminal_id).bind(expires_at).execute(&mut *transaction).await?;
        transaction.commit().await?;
        Ok(TokenResponse {
            access_token: token,
            expires_in: SESSION_SECONDS,
        })
    }

    /// Resolves a nonexpired token, checking the device is still active and its
    /// registered scope still matches the session. Revocation takes effect immediately.
    ///
    /// # Errors
    /// Returns unauthorized for expired, unknown, revoked, or stale-scope tokens.
    pub async fn authenticate(&self, token: &str, now: i64) -> Result<SyncScope, CloudError> {
        if token.is_empty() || token.len() > 256 {
            return Err(CloudError::Unauthorized);
        }
        let row = sqlx::query("SELECT s.tenant_id, s.branch_id, s.terminal_id FROM cloud_sessions s
            JOIN cloud_devices d ON d.device_id = s.device_id AND d.is_active = 1
              AND d.tenant_id = s.tenant_id AND d.branch_id = s.branch_id AND d.terminal_id = s.terminal_id
            WHERE s.token_hash = ? AND s.expires_at > ?")
            .bind(Sha256::digest(token.as_bytes()).to_vec()).bind(now).fetch_optional(&self.pool).await?.ok_or(CloudError::Unauthorized)?;
        scope_from_row(&row)
    }
}

fn scope_from_row(row: &sqlx::sqlite::SqliteRow) -> Result<SyncScope, CloudError> {
    Ok(SyncScope {
        tenant_id: row.try_get("tenant_id")?,
        branch_id: row.try_get("branch_id")?,
        terminal_id: row.try_get("terminal_id")?,
    })
}

fn secret_mac(salt: &str, secret: &str) -> Result<Hmac<Sha256>, CloudError> {
    let mut mac =
        Hmac::<Sha256>::new_from_slice(salt.as_bytes()).map_err(|_| invalid("device hash key"))?;
    mac.update(secret.as_bytes());
    Ok(mac)
}
