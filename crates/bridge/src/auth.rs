use std::{
    collections::HashMap,
    fmt,
    net::IpAddr,
    time::{Duration, Instant},
};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use dzybills_domain::{Permission, permits_any};
use rand::{RngCore, rngs::OsRng};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::Row;
use url::Url;

use crate::{BridgeError, State, invalid, now};

/// One-use pairing secret. Debug output deliberately redacts the token.
pub struct PairingToken {
    /// Base64url SHA-256 fingerprint of the desktop's public key.
    pub tls_pin: String,
    /// Show only in the local pairing screen; never log or persist in plaintext.
    pub token: String,
    /// Expiry as Unix seconds, normally five minutes after creation.
    pub expires_at: i64,
}

impl fmt::Debug for PairingToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PairingToken")
            .field("token", &"[REDACTED]")
            .field("tls_pin", &self.tls_pin)
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

impl PairingToken {
    /// One-time token and desktop key fingerprint for manual entry.
    #[must_use]
    pub fn pairing_code(&self) -> String {
        format!("{}.{}", self.token, self.tls_pin)
    }

    /// Builds the v2 QR payload using the verified desktop LAN base URL.
    ///
    /// # Errors
    /// Returns validation error for credentials, paths, queries, fragments or non-HTTPS URLs.
    pub fn qr_payload(&self, base_url: &str) -> Result<String, BridgeError> {
        let base = Url::parse(base_url).map_err(|_| invalid("invalid desktop base URL"))?;
        if base.scheme() != "https"
            || base.host_str().is_none()
            || !base.username().is_empty()
            || base.password().is_some()
            || base.path() != "/"
            || base.query().is_some()
            || base.fragment().is_some()
        {
            return Err(invalid(
                "use https://<desktop-lan-ip>:<port> without credentials or path",
            ));
        }
        let query = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("v", "2")
            .append_pair("url", base_url.trim_end_matches('/'))
            .append_pair("token", &self.pairing_code())
            .finish();
        Ok(format!("dzybills://pair?{query}"))
    }
}

/// Paired device metadata safe to show in a local administration list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MobileDevice {
    /// Phone-generated device identity.
    pub id: String,
    /// Operator-supplied device name.
    pub name: String,
    /// Tenant owner.
    pub tenant_id: String,
    /// Branch owner.
    pub branch_id: String,
    /// Desktop terminal owner.
    pub terminal_id: String,
    /// Pairing Unix seconds.
    pub created_at: i64,
    /// Last authenticated request Unix seconds.
    pub last_seen_at: Option<i64>,
    /// Revocation Unix seconds, if revoked.
    pub revoked_at: Option<i64>,
    /// Bearer expiry Unix seconds (30 days).
    pub expires_at: i64,
}

#[derive(Default)]
pub(crate) struct PairingAttempts {
    peers: HashMap<IpAddr, (Instant, u32)>,
    total: Option<(Instant, u32)>,
}
impl PairingAttempts {
    pub(crate) fn attempt(&mut self, peer: IpAddr) -> Result<(), BridgeError> {
        let time = Instant::now();
        self.peers
            .retain(|_, (start, _)| time.duration_since(*start) < Duration::from_secs(60));
        if self.peers.len() >= 1024 && !self.peers.contains_key(&peer) {
            return Err(BridgeError::PairingRateLimited);
        }
        let total = self.total.get_or_insert((time, 0));
        if time.duration_since(total.0) >= Duration::from_secs(60) {
            *total = (time, 0);
        }
        let entry = self.peers.entry(peer).or_insert((time, 0));
        entry.1 = entry.1.saturating_add(1);
        total.1 = total.1.saturating_add(1);
        if entry.1 > 10 || total.1 > 60 {
            return Err(BridgeError::PairingRateLimited);
        }
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PairRequest {
    token: String,
    device_id: String,
    device_name: String,
}

pub(crate) fn token_hash(token: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(token.as_bytes()))
}
fn new_token() -> Result<String, BridgeError> {
    let mut secret = [0; 32];
    OsRng
        .try_fill_bytes(&mut secret)
        .map_err(|_| invalid("secure random source unavailable"))?;
    Ok(URL_SAFE_NO_PAD.encode(secret))
}

impl State {
    pub(crate) async fn authorize_actor(
        &self,
        permission: Option<Permission>,
    ) -> Result<(), BridgeError> {
        let c = &self.scope;
        let valid:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM users u JOIN branches b ON b.id = u.branch_id AND b.tenant_id = u.tenant_id JOIN terminals t ON t.branch_id = b.id WHERE u.id = ? AND u.is_active = 1 AND u.tenant_id = ? AND u.branch_id = ? AND t.id = ? AND b.id = COALESCE((SELECT value FROM app_settings WHERE setting_key = 'active_branch'), b.id))")
            .bind(&self.actor).bind(&c.tenant_id).bind(&c.branch_id).bind(&c.terminal_id).fetch_one(self.database.pool()).await?;
        let roles = self.database.user_roles(&self.actor).await?;
        if !valid
            || !(permits_any(&roles, Permission::Purchase)
                || permits_any(&roles, Permission::ManageInventory)
                || permits_any(&roles, Permission::Bill))
            || permission.is_some_and(|p| !permits_any(&roles, p))
        {
            return Err(BridgeError::Unauthorized);
        }
        Ok(())
    }

    pub(crate) async fn create_pairing_token(&self) -> Result<PairingToken, BridgeError> {
        self.authorize_actor(Some(Permission::Bill)).await?;
        let token = new_token()?;
        let created = now()?;
        let expires_at = created + 300;
        let c = &self.scope;
        sqlx::query("INSERT INTO mobile_pairing_tokens(token_hash,tenant_id,branch_id,terminal_id,expires_at,created_at) VALUES(?,?,?,?,?,?)")
            .bind(token_hash(&token)).bind(&c.tenant_id).bind(&c.branch_id).bind(&c.terminal_id).bind(expires_at).bind(created).execute(self.database.pool()).await?;
        Ok(PairingToken {
            token,
            expires_at,
            tls_pin: self.tls_pin.clone(),
        })
    }

    pub(crate) async fn pair(&self, request: PairRequest) -> Result<Value, BridgeError> {
        self.authorize_actor(None).await?;
        let id = request.device_id.trim();
        let name = request.device_name.trim();
        if id.is_empty()
            || id.len() > 120
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
            || name.is_empty()
            || name.chars().count() > 120
            || name.contains(char::is_control)
        {
            return Err(invalid("device identity/name is invalid"));
        }
        if request.token.len() != 43 {
            return Err(BridgeError::Unauthorized);
        }
        let created = now()?;
        let expires = created + 30 * 24 * 60 * 60;
        let token = new_token()?;
        let c = &self.scope;
        let mut tx = self.database.pool().begin().await?;
        let used=sqlx::query("UPDATE mobile_pairing_tokens SET used_at = ? WHERE token_hash = ? AND tenant_id = ? AND branch_id = ? AND terminal_id = ? AND used_at IS NULL AND expires_at > ?")
            .bind(created).bind(token_hash(&request.token)).bind(&c.tenant_id).bind(&c.branch_id).bind(&c.terminal_id).bind(created).execute(&mut *tx).await?;
        if used.rows_affected() != 1 {
            return Err(BridgeError::Unauthorized);
        }
        let saved=sqlx::query("INSERT INTO mobile_devices(id,tenant_id,branch_id,terminal_id,name,token_hash,expires_at,created_at,last_seen_at) VALUES(?,?,?,?,?,?,?,?,?) ON CONFLICT(id) DO UPDATE SET name = excluded.name, token_hash = excluded.token_hash, expires_at = excluded.expires_at, last_seen_at = excluded.last_seen_at, revoked_at = NULL WHERE mobile_devices.tenant_id = excluded.tenant_id AND mobile_devices.branch_id = excluded.branch_id AND mobile_devices.terminal_id = excluded.terminal_id")
            .bind(id).bind(&c.tenant_id).bind(&c.branch_id).bind(&c.terminal_id).bind(name).bind(token_hash(&token)).bind(expires).bind(created).bind(created).execute(&mut *tx).await?;
        if saved.rows_affected() != 1 {
            return Err(BridgeError::Conflict(
                "device ID belongs to another desktop scope".to_owned(),
            ));
        }
        let identity=sqlx::query("SELECT t.name AS tenant_name, b.name AS branch_name FROM tenants t JOIN branches b ON b.tenant_id = t.id WHERE t.id = ? AND b.id = ?")
            .bind(&c.tenant_id).bind(&c.branch_id).fetch_one(&mut *tx).await?;
        let tenant: String = identity.try_get("tenant_name")?;
        let branch: String = identity.try_get("branch_name")?;
        tx.commit().await?;
        Ok(
            json!({"device_token":token,"tenant_name":tenant,"branch_name":branch,"expires_at":expires.to_string()}),
        )
    }

    pub(crate) async fn authenticate(&self, token: &str) -> Result<String, BridgeError> {
        self.authorize_actor(None).await?;
        if token.len() != 43 {
            return Err(BridgeError::Unauthorized);
        }
        let c = &self.scope;
        let time = now()?;
        let id:Option<String>=sqlx::query_scalar("UPDATE mobile_devices SET last_seen_at = ? WHERE token_hash = ? AND tenant_id = ? AND branch_id = ? AND terminal_id = ? AND revoked_at IS NULL AND expires_at > ? RETURNING id")
            .bind(time).bind(token_hash(token)).bind(&c.tenant_id).bind(&c.branch_id).bind(&c.terminal_id).bind(time).fetch_optional(self.database.pool()).await?;
        id.ok_or(BridgeError::Unauthorized)
    }

    pub(crate) async fn devices(&self) -> Result<Vec<MobileDevice>, BridgeError> {
        self.authorize_actor(Some(Permission::Bill)).await?;
        let c = &self.scope;
        let rows=sqlx::query("SELECT id,name,tenant_id,branch_id,terminal_id,created_at,last_seen_at,revoked_at,expires_at FROM mobile_devices WHERE tenant_id = ? AND branch_id = ? AND terminal_id = ? ORDER BY created_at,id LIMIT 1000")
            .bind(&c.tenant_id).bind(&c.branch_id).bind(&c.terminal_id).fetch_all(self.database.pool()).await?;
        rows.iter()
            .map(|r| {
                Ok(MobileDevice {
                    id: r.try_get("id")?,
                    name: r.try_get("name")?,
                    tenant_id: r.try_get("tenant_id")?,
                    branch_id: r.try_get("branch_id")?,
                    terminal_id: r.try_get("terminal_id")?,
                    created_at: r.try_get("created_at")?,
                    last_seen_at: r.try_get("last_seen_at")?,
                    revoked_at: r.try_get("revoked_at")?,
                    expires_at: r.try_get("expires_at")?,
                })
            })
            .collect()
    }

    pub(crate) async fn revoke_device(&self, id: &str) -> Result<bool, BridgeError> {
        self.authorize_actor(Some(Permission::Bill)).await?;
        let c = &self.scope;
        Ok(sqlx::query("UPDATE mobile_devices SET revoked_at = ? WHERE id = ? AND tenant_id = ? AND branch_id = ? AND terminal_id = ? AND revoked_at IS NULL")
            .bind(now()?).bind(id).bind(&c.tenant_id).bind(&c.branch_id).bind(&c.terminal_id).execute(self.database.pool()).await?.rows_affected()==1)
    }
}
