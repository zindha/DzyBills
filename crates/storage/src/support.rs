//! Offline support protocol v1. Files use compact UTF-8 JSON in declaration
//! order, no trailing newline. Sign the complete canonical `ApprovalPayload`.
//! Times are Unix seconds; binary fields use padded standard Base64.

use super::{
    Attempt, Database, RecoveryRejected, RecoveryUnavailable, StorageError, crypto,
    current_timestamp, hash_password, record_audit, reset_credentials,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use dzybills_domain::{Permission, Role, permits_any, validate_password_change};
use rand::{RngCore, rngs::OsRng};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use uuid::Uuid;

#[cfg(test)]
#[path = "support_tests.rs"]
mod tests;

pub const MAX_LIFETIME_SECONDS: i64 = 7 * 86400;
pub const MAX_FILE_BYTES: usize = 16384;

/// A release-pinned verification key. Never reuse an ID for different bytes.
pub struct SupportKey {
    pub key_id: &'static str,
    pub public_key: [u8; 32],
    pub revoked: bool,
}

/// No support key is approved for distribution yet. This is the sole trust root.
#[must_use]
pub fn trusted_support_keys() -> &'static [SupportKey] {
    #[cfg(not(test))]
    {
        &[]
    }
    #[cfg(test)]
    {
        tests::keys()
    }
}

fn trusted(id: &str) -> Result<&'static SupportKey, StorageError> {
    let mut matches = trusted_support_keys().iter().filter(|k| k.key_id == id);
    let key = matches.next().ok_or(RecoveryRejected)?;
    require(!key.revoked && matches.next().is_none())?;
    Ok(key)
}

/// Administrator selection. Storage looks up the reset identity and revision.
pub enum SupportTarget {
    Reset {
        user_id: String,
    },
    Create {
        username: String,
        display_name: String,
        branch_id: String,
        role_codes: Vec<String>,
    },
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum SupportOperation {
    Reset {
        user_id: String,
        username: String,
        credential_revision: i64,
    },
    Create {
        username: String,
        display_name: String,
        branch_id: String,
        role_codes: Vec<String>,
    },
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecoveryRequestFile {
    pub version: u8,
    pub request_id: String,
    pub key_id: String,
    pub installation_id: String,
    pub tenant_id: String,
    pub challenge: String,
    pub created_at: i64,
    pub expires_at: i64,
    pub operation: SupportOperation,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalPayload {
    pub approval_id: String,
    pub operator_id: String,
    pub issued_at: i64,
    pub expires_at: i64,
    pub request: RecoveryRequestFile,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    payload: ApprovalPayload,
    signature: String,
}

/// Keep this immutable review until confirmation; drop it on cancellation.
pub struct ApprovalSummary {
    payload: ApprovalPayload,
    bytes: Vec<u8>,
}

impl ApprovalSummary {
    #[must_use]
    pub fn payload(&self) -> &ApprovalPayload {
        &self.payload
    }
}

fn require(ok: bool) -> Result<(), StorageError> {
    if ok { Ok(()) } else { Err(RecoveryRejected) }
}

fn canonical(value: &impl Serialize) -> Result<Vec<u8>, StorageError> {
    let bytes = serde_json::to_vec(value).map_err(|_| RecoveryRejected)?;
    require(bytes.len() <= MAX_FILE_BYTES)?;
    Ok(bytes)
}

fn parse<T: DeserializeOwned + Serialize>(bytes: &[u8]) -> Result<T, StorageError> {
    require(bytes.len() <= MAX_FILE_BYTES)?;
    let value = serde_json::from_slice(bytes).map_err(|_| RecoveryRejected)?;
    require(canonical(&value)? == bytes)?;
    Ok(value)
}

fn id(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 128
        && text
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.-@".contains(&c))
}

fn uuid(text: &str) -> bool {
    Uuid::parse_str(text).is_ok_and(|v| !v.is_nil() && v.to_string() == text)
}

fn binary<const N: usize>(text: &str) -> Result<[u8; N], StorageError> {
    STANDARD
        .decode(text)
        .map_err(|_| RecoveryRejected)?
        .try_into()
        .map_err(|_| RecoveryRejected)
}

impl RecoveryRequestFile {
    /// Parse an untrusted request on the operator side, including time checks.
    pub fn parse(bytes: &[u8], now: i64) -> Result<Self, StorageError> {
        let request: Self = parse(bytes)?;
        request.validate(now)?;
        Ok(request)
    }

    pub fn canonical_bytes(&self) -> Result<Vec<u8>, StorageError> {
        canonical(self)
    }

    fn validate(&self, now: i64) -> Result<(), StorageError> {
        require(
            self.version == 1
                && uuid(&self.request_id)
                && id(&self.key_id)
                && uuid(&self.tenant_id)
                && self.installation_id.len() == 32
                && self
                    .installation_id
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                && self.created_at >= 0
                && self.created_at <= now
                && now < self.expires_at
                && self.expires_at - self.created_at <= MAX_LIFETIME_SECONDS,
        )?;
        binary::<32>(&self.challenge)?;
        match &self.operation {
            SupportOperation::Reset {
                user_id,
                username,
                credential_revision,
            } => require(uuid(user_id) && *credential_revision >= 0 && clean(username)),
            SupportOperation::Create {
                username,
                display_name,
                branch_id,
                role_codes,
            } => require(
                uuid(branch_id)
                    && clean(display_name)
                    && (3..=40).contains(&username.len())
                    && username.bytes().all(|b| {
                        b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_')
                    })
                    && !role_codes.is_empty()
                    && role_codes.windows(2).all(|w| w[0] < w[1])
                    && role_codes
                        .iter()
                        .all(|code| Role::from_code(code).is_some_and(|role| role.code() == code)),
            ),
        }
    }
}

fn clean(text: &str) -> bool {
    !text.is_empty() && text.trim() == text && !text.chars().any(char::is_control)
}

impl ApprovalPayload {
    /// Check before signing. The operator must also match the key ID to their key.
    pub fn validate(&self, now: i64) -> Result<(), StorageError> {
        self.request.validate(now)?;
        require(
            uuid(&self.approval_id)
                && id(&self.operator_id)
                && self.request.created_at <= self.issued_at
                && self.issued_at <= now
                && now < self.expires_at
                && self.expires_at <= self.request.expires_at,
        )
    }
    pub fn canonical_bytes(&self) -> Result<Vec<u8>, StorageError> {
        canonical(self)
    }
    pub fn signed_bytes(&self, signature: &[u8; 64]) -> Result<Vec<u8>, StorageError> {
        canonical(&Envelope {
            payload: self.clone(),
            signature: STANDARD.encode(signature),
        })
    }
}

impl Attempt {
    async fn support_admin(
        db: &Database,
        actor: &str,
        password: &str,
    ) -> Result<Self, StorageError> {
        let (mut a, _) = Self::reauthenticate(db, actor, password).await?;
        let roles: Vec<String> = sqlx::query_scalar(
            "SELECT r.code FROM user_roles ur JOIN roles r ON r.id=ur.role_id
             WHERE ur.user_id=? AND r.tenant_id=?",
        )
        .bind(actor)
        .bind(&a.context.tenant_id)
        .fetch_all(&mut *a.tx)
        .await?;
        if !permits_any(&roles, Permission::Administer) {
            return a.reject(None).await;
        }
        Ok(a)
    }

    async fn enrollment(&mut self, key: &SupportKey) -> Result<String, StorageError> {
        sqlx::query_scalar(
            "SELECT installation_id FROM support_enrollments
             JOIN support_installation USING(installation_id)
             WHERE tenant_id=? AND key_id=? AND public_key=?",
        )
        .bind(&self.context.tenant_id)
        .bind(key.key_id)
        .bind(key.public_key.as_slice())
        .fetch_optional(&mut *self.tx)
        .await?
        .ok_or(RecoveryRejected)
    }

    async fn check_target(&mut self, op: &SupportOperation) -> Result<(), StorageError> {
        let tenant = &self.context.tenant_id;
        match op {
            SupportOperation::Reset {
                user_id,
                username,
                credential_revision,
            } => require(
                sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM users WHERE tenant_id=? AND id=?
                     AND username=? AND credential_revision=? AND is_active=1)",
                )
                .bind(tenant)
                .bind(user_id)
                .bind(username)
                .bind(credential_revision)
                .fetch_one(&mut *self.tx)
                .await?,
            ),
            SupportOperation::Create {
                branch_id,
                username,
                role_codes,
                ..
            } => {
                require(
                    sqlx::query_scalar(
                        "SELECT EXISTS(SELECT 1 FROM branches WHERE tenant_id=? AND id=?)
                     AND NOT EXISTS(SELECT 1 FROM users WHERE tenant_id=? AND username=?)",
                    )
                    .bind(tenant)
                    .bind(branch_id)
                    .bind(tenant)
                    .bind(username)
                    .fetch_one(&mut *self.tx)
                    .await?,
                )?;
                for code in role_codes {
                    require(
                        sqlx::query_scalar(
                            "SELECT EXISTS(SELECT 1 FROM roles WHERE tenant_id=? AND code=?)",
                        )
                        .bind(tenant)
                        .bind(code)
                        .fetch_one(&mut *self.tx)
                        .await?,
                    )?;
                }
                Ok(())
            }
        }
    }

    async fn verify_approval(&mut self, bytes: &[u8]) -> Result<ApprovalPayload, StorageError> {
        let Envelope { payload, signature } = parse(bytes)?;
        payload.validate(self.now)?;
        let request = &payload.request;
        let key = trusted(&request.key_id)?;
        crypto::verify_support_signature(
            &key.public_key,
            &payload.canonical_bytes()?,
            &binary(&signature)?,
        )
        .map_err(|_| RecoveryRejected)?;
        require(
            request.tenant_id == self.context.tenant_id
                && request.installation_id == self.enrollment(key).await?,
        )?;
        require(
            sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM support_requests
             WHERE request_id=? AND tenant_id=? AND key_id=?
             AND canonical_request=? AND expires_at=? AND expires_at>?)
             AND NOT EXISTS(SELECT 1 FROM support_consumed WHERE approval_id=? OR request_id=?)",
            )
            .bind(&request.request_id)
            .bind(&request.tenant_id)
            .bind(key.key_id)
            .bind(request.canonical_bytes()?)
            .bind(request.expires_at)
            .bind(self.now)
            .bind(&payload.approval_id)
            .bind(&request.request_id)
            .fetch_one(&mut *self.tx)
            .await?,
        )?;
        self.check_target(&request.operation).await?;
        Ok(payload)
    }

    async fn verified(mut self, bytes: &[u8]) -> Result<(Self, ApprovalPayload), StorageError> {
        match self.verify_approval(bytes).await {
            Ok(payload) => Ok((self, payload)),
            Err(RecoveryRejected) => {
                self.finish("support.rejected", None).await?;
                Err(RecoveryRejected)
            }
            Err(e) => Err(e),
        }
    }

    async fn support_audit(
        mut self,
        event: &str,
        entity: &str,
        actor: Option<&str>,
        details: serde_json::Value,
    ) -> Result<(), StorageError> {
        record_audit(
            &mut *self.tx,
            &self.context,
            event,
            "support",
            entity,
            &details.to_string(),
            actor,
            self.now,
        )
        .await?;
        self.tx.commit().await?;
        Ok(())
    }
}

impl Database {
    /// Stable local identifier to display before opt-in.
    pub async fn support_installation_id(&self) -> Result<String, StorageError> {
        Ok(
            sqlx::query_scalar("SELECT installation_id FROM support_installation")
                .fetch_one(&self.pool)
                .await?,
        )
    }

    /// Reauthenticate the signed-in administrator and pin one release key.
    pub async fn enroll_support(
        &self,
        actor: &str,
        password: &str,
        key_id: &str,
    ) -> Result<(), StorageError> {
        let key = trusted(key_id)?;
        let mut a = Attempt::support_admin(self, actor, password).await?;
        let result = sqlx::query(
            "INSERT INTO support_enrollments
             (tenant_id,key_id,installation_id,public_key,administrator_id,enrolled_at)
             SELECT ?,?,installation_id,?,?,? FROM support_installation WHERE singleton=1
             ON CONFLICT(tenant_id,key_id) DO NOTHING",
        )
        .bind(&a.context.tenant_id)
        .bind(key_id)
        .bind(key.public_key.as_slice())
        .bind(actor)
        .bind(a.now)
        .execute(&mut *a.tx)
        .await?;
        require(result.rows_affected() == 1)?;
        a.support_audit(
            "support.enrolled",
            key_id,
            Some(actor),
            serde_json::json!({"key_id":key_id}),
        )
        .await
    }

    /// Export only the returned canonical bytes. No password is part of the request.
    pub async fn create_support_request(
        &self,
        actor: &str,
        password: &str,
        key_id: &str,
        target: SupportTarget,
    ) -> Result<RecoveryRequestFile, StorageError> {
        let key = trusted(key_id)?;
        let mut a = Attempt::support_admin(self, actor, password).await?;
        let installation_id = a.enrollment(key).await?;
        let tenant_id = a.context.tenant_id.clone();
        let operation = match target {
            SupportTarget::Reset { user_id } => {
                let (username, credential_revision) = sqlx::query_as(
                    "SELECT username,credential_revision FROM users
                     WHERE id=? AND tenant_id=? AND is_active=1",
                )
                .bind(&user_id)
                .bind(&tenant_id)
                .fetch_optional(&mut *a.tx)
                .await?
                .ok_or(RecoveryRejected)?;
                SupportOperation::Reset {
                    user_id,
                    username,
                    credential_revision,
                }
            }
            SupportTarget::Create {
                username,
                display_name,
                branch_id,
                mut role_codes,
            } => {
                role_codes.sort();
                SupportOperation::Create {
                    username,
                    display_name,
                    branch_id,
                    role_codes,
                }
            }
        };
        let mut challenge = [0u8; 32];
        OsRng
            .try_fill_bytes(&mut challenge)
            .map_err(|_| RecoveryUnavailable)?;
        let request = RecoveryRequestFile {
            version: 1,
            request_id: Uuid::new_v4().to_string(),
            key_id: key_id.into(),
            installation_id,
            tenant_id,
            challenge: STANDARD.encode(challenge),
            created_at: a.now,
            expires_at: a.now + MAX_LIFETIME_SECONDS,
            operation,
        };
        request.validate(a.now)?;
        a.check_target(&request.operation).await?;
        sqlx::query("DELETE FROM support_requests WHERE tenant_id=? AND expires_at<=?")
            .bind(&request.tenant_id)
            .bind(a.now)
            .execute(&mut *a.tx)
            .await?;
        sqlx::query(
            "INSERT INTO support_requests
             (request_id,tenant_id,key_id,canonical_request,expires_at) VALUES(?,?,?,?,?)",
        )
        .bind(&request.request_id)
        .bind(&request.tenant_id)
        .bind(key_id)
        .bind(request.canonical_bytes()?)
        .bind(request.expires_at)
        .execute(&mut *a.tx)
        .await?;
        a.support_audit(
            "support.requested",
            &request.request_id,
            Some(actor),
            serde_json::json!({"key_id":key_id}),
        )
        .await?;
        Ok(request)
    }

    /// Verify without consuming. Display `payload()` before asking for a password.
    pub async fn inspect_support_approval(
        &self,
        bytes: &[u8],
    ) -> Result<ApprovalSummary, StorageError> {
        let (a, payload) = Attempt::start(self).await?.verified(bytes).await?;
        a.support_audit(
            "support.inspected",
            &payload.approval_id,
            None,
            audit_details(&payload),
        )
        .await?;
        Ok(ApprovalSummary {
            payload,
            bytes: bytes.to_vec(),
        })
    }

    /// Reverify the exact reviewed file under a write reservation. No caller-supplied
    /// account, role or operation can override the signed request.
    pub async fn apply_support_approval(
        &self,
        review: &ApprovalSummary,
        password: &str,
    ) -> Result<(), StorageError> {
        validate_password_change(password)?;
        let (mut a, payload) = Attempt::start(self).await?.verified(&review.bytes).await?;
        require(payload == review.payload)?;
        let r = &payload.request;
        let (event, user) = match &r.operation {
            SupportOperation::Reset {
                user_id,
                credential_revision,
                ..
            } => {
                reset_credentials(
                    &mut a.tx,
                    &r.tenant_id,
                    user_id,
                    *credential_revision,
                    password,
                    a.now,
                )
                .await?;
                ("support.reset", user_id.clone())
            }
            SupportOperation::Create {
                username,
                display_name,
                branch_id,
                role_codes,
            } => {
                let user = Uuid::new_v4().to_string();
                sqlx::query(
                    "INSERT INTO users(id,tenant_id,branch_id,username,display_name,
                     password_hash,is_active,created_at,updated_at) VALUES(?,?,?,?,?,?,1,?,?)",
                )
                .bind(&user)
                .bind(&r.tenant_id)
                .bind(branch_id)
                .bind(username)
                .bind(display_name)
                .bind(hash_password(password)?)
                .bind(a.now)
                .bind(a.now)
                .execute(&mut *a.tx)
                .await?;
                for code in role_codes {
                    let result = sqlx::query(
                        "INSERT INTO user_roles(user_id,role_id,assigned_at)
                         SELECT ?,id,? FROM roles WHERE tenant_id=? AND code=?",
                    )
                    .bind(&user)
                    .bind(a.now)
                    .bind(&r.tenant_id)
                    .bind(code)
                    .execute(&mut *a.tx)
                    .await?;
                    require(result.rows_affected() == 1)?;
                }
                ("support.created", user)
            }
        };
        payload.validate(current_timestamp()?)?;
        sqlx::query(
            "INSERT INTO support_consumed(approval_id,request_id,consumed_at) VALUES(?,?,?)",
        )
        .bind(&payload.approval_id)
        .bind(&r.request_id)
        .bind(a.now)
        .execute(&mut *a.tx)
        .await?;
        require(
            sqlx::query("DELETE FROM support_requests WHERE request_id=?")
                .bind(&r.request_id)
                .execute(&mut *a.tx)
                .await?
                .rows_affected()
                == 1,
        )?;
        a.support_audit(event, &user, None, audit_details(&payload))
            .await
    }
}

fn audit_details(p: &ApprovalPayload) -> serde_json::Value {
    serde_json::json!({"key_id":p.request.key_id,"operator_id":p.operator_id,"approval_id":p.approval_id,"request_id":p.request.request_id})
}
