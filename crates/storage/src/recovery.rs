//! Local account recovery. Signed resets must bind `users.credential_revision`
//! to requests and call `reset_credentials` inside the approval transaction.
//! The credentials trigger invalidates pending enrollment on every password
//! change. A support request for an older revision must always be rejected.

#[path = "support.rs"]
pub mod support;

use argon2::{Argon2, PasswordHash, PasswordVerifier};
use dzybills_domain::validate_password_change;
use sqlx::{Sqlite, SqliteConnection, Transaction};
use uuid::Uuid;

use super::StorageError::{RecoveryRejected, RecoveryUnavailable};
use super::{
    BranchContext, Database, StorageError, current_timestamp, hash_password,
    inventory::record_audit, recovery_crypto as crypto,
};

/// Sensitive setup data for the account-security screen. Discard on navigation.
pub struct RecoveryEnrollment {
    /// Base32 key for manual entry.
    pub manual_key: String,
    /// Authenticator URI to encode locally as a QR code.
    pub otpauth_uri: String,
}

const ENROLLMENT_SECONDS: i64 = 600;
const COOLDOWN: i64 = 900;
const USER_LIMIT: i64 = 5;
const INSTALLATION_LIMIT: i64 = 30;

// Acquire the SQLite write reservation before reading any credential. This
// also serializes independent pools and processes using the same database.
struct Attempt {
    tx: Transaction<'static, Sqlite>,
    context: BranchContext,
    now: i64,
}

impl Attempt {
    async fn start(db: &Database) -> Result<Self, StorageError> {
        let context = db.branch_context().await?;
        let tx = db.pool.begin_with("BEGIN IMMEDIATE").await?;
        Ok(Self {
            tx,
            context,
            now: current_timestamp()?,
        })
    }

    async fn finish(mut self, event: &'static str, user: Option<&str>) -> Result<(), StorageError> {
        record_audit(
            &mut *self.tx,
            &self.context,
            event,
            "user",
            user.unwrap_or("unknown"),
            "{}",
            user,
            self.now,
        )
        .await?;
        self.tx.commit().await?;
        Ok(())
    }

    async fn limited(&mut self, scope: &str) -> Result<bool, StorageError> {
        sqlx::query("DELETE FROM recovery_attempts WHERE last_failure <= ?")
            .bind(self.now - COOLDOWN)
            .execute(&mut *self.tx)
            .await?;
        Ok(sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM recovery_attempts
            WHERE (scope=? AND failures>=?) OR (scope='installation' AND failures>=?))",
        )
        .bind(scope)
        .bind(USER_LIMIT)
        .bind(INSTALLATION_LIMIT)
        .fetch_one(&mut *self.tx)
        .await?)
    }

    async fn reject<T>(mut self, scope: Option<&str>) -> Result<T, StorageError> {
        // Blocked attempts never extend the cooldown or allocate new buckets.
        if let Some(scope) = scope {
            sqlx::query(
                "INSERT INTO recovery_attempts(scope,failures,last_failure)
                VALUES (?,1,?),('installation',1,?) ON CONFLICT(scope) DO UPDATE SET
                failures=failures+1,last_failure=excluded.last_failure",
            )
            .bind(scope)
            .bind(self.now)
            .bind(self.now)
            .execute(&mut *self.tx)
            .await?;
        }
        self.finish("recovery.rejected", None).await?;
        Err(RecoveryRejected)
    }

    async fn reauthenticate(
        db: &Database,
        id: &str,
        password: &str,
    ) -> Result<(Self, String), StorageError> {
        let mut attempt = Self::start(db).await?;
        let scope = format!("password:{id}");
        if attempt.limited(&scope).await? {
            return attempt.reject(None).await;
        }
        let row: Option<(String, String)> = sqlx::query_as(
            "SELECT username,password_hash FROM users
            WHERE id=? AND tenant_id=? AND is_active=1",
        )
        .bind(id)
        .bind(&attempt.context.tenant_id)
        .fetch_optional(&mut *attempt.tx)
        .await?;
        if let Some((username, hash)) = row {
            if PasswordHash::new(&hash).is_ok_and(|parsed| {
                Argon2::default()
                    .verify_password(password.as_bytes(), &parsed)
                    .is_ok()
            }) {
                attempt.clear(&scope).await?;
                return Ok((attempt, username));
            }
        }
        attempt.reject(Some(&scope)).await
    }

    async fn clear(&mut self, scope: &str) -> Result<(), StorageError> {
        sqlx::query("DELETE FROM recovery_attempts WHERE scope=?")
            .bind(scope)
            .execute(&mut *self.tx)
            .await?;
        Ok(())
    }

    async fn cancel(&mut self, id: &str) -> Result<bool, StorageError> {
        let removed = sqlx::query(
            "DELETE FROM recovery_pending WHERE user_id=? AND user_id IN
            (SELECT id FROM users WHERE tenant_id=?)",
        )
        .bind(id)
        .bind(&self.context.tenant_id)
        .execute(&mut *self.tx)
        .await?;
        Ok(removed.rows_affected() == 1)
    }

    async fn rotate(mut self, id: &str, event: &'static str) -> Result<Vec<String>, StorageError> {
        self.cancel(id).await?;
        sqlx::query("DELETE FROM recovery_backup_codes WHERE user_id=?")
            .bind(id)
            .execute(&mut *self.tx)
            .await?;
        let mut codes = Vec::new();
        for slot in 1..=5 {
            // A public slot selects one Argon2 hash; all random bits stay secret.
            let code = format!("{slot}-{}", Uuid::new_v4()).to_ascii_uppercase();
            let hash = crypto::hash_backup_code(&code).map_err(|_| RecoveryUnavailable)?;
            sqlx::query("INSERT INTO recovery_backup_codes(user_id,slot,code_hash) VALUES (?,?,?)")
                .bind(id)
                .bind(slot)
                .bind(hash)
                .execute(&mut *self.tx)
                .await?;
            codes.push(code);
        }
        self.finish(event, Some(id)).await?;
        Ok(codes)
    }
}

impl Database {
    /// Reauthenticate and stage a protected secret for ten minutes. Active factors remain usable.
    ///
    /// # Errors
    /// Rejects bad credentials, unavailable protection, or database failure.
    pub async fn begin_recovery_enrollment(
        &self,
        user_id: &str,
        password: &str,
    ) -> Result<RecoveryEnrollment, StorageError> {
        let (mut a, username) = Attempt::reauthenticate(self, user_id, password).await?;
        let secret = crypto::generate_totp_secret().map_err(|_| RecoveryUnavailable)?;
        let protected = crypto::protect_secret(&secret).map_err(|_| RecoveryUnavailable)?;
        let totp = crypto::totp_for_secret(&secret, &username).map_err(|_| RecoveryUnavailable)?;
        sqlx::query(
            "INSERT INTO recovery_pending(user_id, protected_secret, expires_at) VALUES (?,?,?)
             ON CONFLICT(user_id) DO UPDATE SET protected_secret=excluded.protected_secret,
             expires_at=excluded.expires_at",
        )
        .bind(user_id)
        .bind(protected)
        .bind(a.now + ENROLLMENT_SECONDS)
        .execute(&mut *a.tx)
        .await?;
        a.finish("recovery.started", Some(user_id)).await?;
        Ok(RecoveryEnrollment {
            manual_key: totp.get_secret_base32(),
            otpauth_uri: totp.get_url(),
        })
    }

    /// Discard only the signed-in user's pending setup, including on navigation.
    ///
    /// # Errors
    /// Returns an error on storage failure. Missing setup is a no-op.
    pub async fn cancel_recovery_enrollment(&self, user_id: &str) -> Result<(), StorageError> {
        let mut a = Attempt::start(self).await?;
        if a.cancel(user_id).await? {
            a.finish("recovery.cancelled", Some(user_id)).await
        } else {
            a.tx.commit().await?;
            Ok(())
        }
    }

    /// Confirm a pending authenticator and return new backup codes once.
    ///
    /// # Errors
    /// Rejects invalid, throttled or expired attempts and storage failures.
    pub async fn confirm_recovery_enrollment(
        &self,
        user_id: &str,
        code: &str,
    ) -> Result<Vec<String>, StorageError> {
        let mut a = Attempt::start(self).await?;
        let scope = format!("confirm:{user_id}");
        if a.limited(&scope).await? {
            return a.reject(None).await;
        }
        let blob: Option<Vec<u8>> = sqlx::query_scalar(
            "SELECT p.protected_secret FROM recovery_pending p JOIN users u ON u.id=p.user_id
             WHERE u.id=? AND u.tenant_id=? AND u.is_active=1 AND p.expires_at>?",
        )
        .bind(user_id)
        .bind(&a.context.tenant_id)
        .bind(a.now)
        .fetch_optional(&mut *a.tx)
        .await?;
        let Some((protected, step)) =
            blob.and_then(|blob| matched_step(&blob, code, a.now, None).map(|step| (blob, step)))
        else {
            return a.reject(Some(&scope)).await;
        };
        sqlx::query(
            "INSERT INTO recovery_factors(user_id, protected_secret, last_step) VALUES (?,?,?)
             ON CONFLICT(user_id) DO UPDATE SET protected_secret=excluded.protected_secret,
             last_step=excluded.last_step",
        )
        .bind(user_id)
        .bind(protected)
        .bind(step)
        .execute(&mut *a.tx)
        .await?;
        a.clear(&scope).await?;
        a.rotate(user_id, "recovery.enrolled").await
    }

    /// Rotate backup codes for an enrolled account after password verification.
    ///
    /// # Errors
    /// Rejects missing enrollment, failed reauthentication or storage failure.
    pub async fn replace_backup_codes(
        &self,
        user_id: &str,
        password: &str,
    ) -> Result<Vec<String>, StorageError> {
        let (mut a, _) = Attempt::reauthenticate(self, user_id, password).await?;
        if !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM recovery_factors WHERE user_id=?)",
        )
        .bind(user_id)
        .fetch_one(&mut *a.tx)
        .await?
        {
            return a.reject(None).await;
        }
        a.rotate(user_id, "recovery.codes_replaced").await
    }

    /// Remove pending setup, authenticator and backup codes after reauthentication.
    ///
    /// # Errors
    /// Rejects failed reauthentication or storage failure.
    pub async fn disable_recovery(
        &self,
        user_id: &str,
        password: &str,
    ) -> Result<(), StorageError> {
        let (mut a, _) = Attempt::reauthenticate(self, user_id, password).await?;
        a.cancel(user_id).await?;
        sqlx::query("DELETE FROM recovery_factors WHERE user_id=?")
            .bind(user_id)
            .execute(&mut *a.tx)
            .await?;
        a.finish("recovery.disabled", Some(user_id)).await
    }

    /// Consume a TOTP step or backup code and reset the password atomically.
    /// The caller must clear desktop session state and require fresh sign-in.
    ///
    /// # Errors
    /// Returns `RecoveryRejected` for all verification failures, or a password
    /// policy or storage error. Failed writes leave the factor usable.
    pub async fn recover_password(
        &self,
        username: &str,
        credential: &str,
        new_password: &str,
    ) -> Result<(), StorageError> {
        validate_password_change(new_password)?;
        let username = username.trim().to_lowercase();
        let scope = format!("user:{username}");
        let mut a = Attempt::start(self).await?;
        if a.limited(&scope).await? {
            return a.reject(None).await;
        }
        let account: Option<(String, i64)> = sqlx::query_as(
            "SELECT id,credential_revision FROM users
            WHERE username=? AND tenant_id=? AND is_active=1",
        )
        .bind(username)
        .bind(&a.context.tenant_id)
        .fetch_optional(&mut *a.tx)
        .await?;
        let id = account.as_ref().map(|(id, _)| id.as_str());
        let event = if credential.len() == 6 {
            if !consume_totp(&mut a.tx, id, credential, a.now).await? {
                return a.reject(Some(&scope)).await;
            }
            "recovery.reset_totp"
        } else {
            if !consume_backup(&mut a.tx, id, credential).await? {
                return a.reject(Some(&scope)).await;
            }
            "recovery.reset_backup"
        };
        let (id, revision) = account.ok_or(RecoveryRejected)?;
        reset_credentials(
            &mut a.tx,
            &a.context.tenant_id,
            &id,
            revision,
            new_password,
            a.now,
        )
        .await?;
        a.clear(&scope).await?;
        a.finish(event, Some(&id)).await
    }
}

fn matched_step(blob: &[u8], code: &str, now: i64, last: Option<u64>) -> Option<i64> {
    let secret = crypto::unprotect_secret(blob).ok()?;
    i64::try_from(crypto::verify_totp(&secret, code, u64::try_from(now).ok()?, last).ok()?).ok()
}

async fn consume_totp(
    conn: &mut SqliteConnection,
    id: Option<&str>,
    code: &str,
    now: i64,
) -> Result<bool, StorageError> {
    let row: Option<(Vec<u8>, i64)> =
        sqlx::query_as("SELECT protected_secret,last_step FROM recovery_factors WHERE user_id=?")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?;
    let Some((blob, last)) = row else {
        return Ok(false);
    };
    let Some(step) = matched_step(
        &blob,
        code,
        now,
        Some(u64::try_from(last).map_err(|_| RecoveryRejected)?),
    ) else {
        return Ok(false);
    };
    Ok(
        sqlx::query("UPDATE recovery_factors SET last_step=? WHERE user_id=? AND last_step<?")
            .bind(step)
            .bind(id)
            .bind(step)
            .execute(conn)
            .await?
            .rows_affected()
            == 1,
    )
}

async fn consume_backup(
    conn: &mut SqliteConnection,
    id: Option<&str>,
    code: &str,
) -> Result<bool, StorageError> {
    if code.len() > 128 {
        return Ok(false);
    }
    let Some(slot) = code
        .trim()
        .trim_start_matches('-')
        .chars()
        .next()
        .and_then(|c| c.to_digit(10))
    else {
        return Ok(false);
    };
    let hash: Option<String> = sqlx::query_scalar(
        "SELECT code_hash FROM recovery_backup_codes WHERE user_id=? AND slot=?",
    )
    .bind(id)
    .bind(slot)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(hash) = hash else {
        // Match the cost of a wrong code for unknown users and consumed slots.
        hash_password("unused recovery slot")?;
        return Ok(false);
    };
    if !crypto::verify_backup_code(code, &hash).unwrap_or(false) {
        return Ok(false);
    }
    Ok(
        sqlx::query("DELETE FROM recovery_backup_codes WHERE user_id=? AND slot=?")
            .bind(id)
            .bind(slot)
            .execute(conn)
            .await?
            .rows_affected()
            == 1,
    )
}

/// Shared with signed resets. Caller verifies and consumes the grant, audits,
/// and commits in this same transaction. The trigger increments the revision.
pub(crate) async fn reset_credentials(
    conn: &mut SqliteConnection,
    tenant_id: &str,
    user_id: &str,
    revision: i64,
    password: &str,
    now: i64,
) -> Result<(), StorageError> {
    validate_password_change(password)?;
    let result = sqlx::query(
        "UPDATE users SET password_hash=?,updated_at=? WHERE id=? AND tenant_id=?
        AND credential_revision=? AND is_active=1",
    )
    .bind(hash_password(password)?)
    .bind(now)
    .bind(user_id)
    .bind(tenant_id)
    .bind(revision)
    .execute(&mut *conn)
    .await?;
    if result.rows_affected() != 1 {
        return Err(RecoveryRejected);
    }
    // Companion credentials have no user binding. Revoke the tenant's devices
    // and unused pairing tokens until the bridge can identify individual users.
    sqlx::query("UPDATE mobile_devices SET revoked_at=? WHERE tenant_id=? AND revoked_at IS NULL")
        .bind(now)
        .bind(tenant_id)
        .execute(&mut *conn)
        .await?;
    sqlx::query("UPDATE mobile_pairing_tokens SET used_at=? WHERE tenant_id=? AND used_at IS NULL")
        .bind(now)
        .bind(tenant_id)
        .execute(conn)
        .await?;
    Ok(())
}
