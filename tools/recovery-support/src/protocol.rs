use crate::Result;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use dzybills_storage::support::{ApprovalPayload, RecoveryRequestFile, SupportOperation};
use ed25519_dalek::{Signer, SigningKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

#[derive(Serialize)]
pub struct PublicKey {
    key_id: String,
    fingerprint: String,
    public_key: String,
    desktop_public_key_hex: String,
}

impl PublicKey {
    pub fn new(key: &SigningKey) -> Self {
        let public = key.verifying_key().to_bytes();
        let fingerprint = format!("{:x}", Sha256::digest(public));
        Self {
            key_id: format!("ed25519-{fingerprint}"),
            fingerprint,
            public_key: STANDARD.encode(public),
            desktop_public_key_hex: public.map(|b| format!("{b:02X}")).join(":"),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Audit {
    operator_id: String,
    request_id: String,
    approval_id: String,
    action: String,
    issued_at: i64,
    key_id: String,
}

pub fn sign(
    key: &SigningKey,
    request: RecoveryRequestFile,
    operator: &str,
    now: i64,
    hours: i64,
) -> Result<(Vec<u8>, Audit)> {
    if request.key_id != PublicKey::new(key).key_id {
        return Err("Request key does not match operator key".into());
    }
    let payload = ApprovalPayload {
        approval_id: Uuid::new_v4().to_string(),
        operator_id: operator.into(),
        issued_at: now,
        expires_at: request
            .expires_at
            .min(now.checked_add(hours * 3600).ok_or("Invalid expiration")?),
        request,
    };
    payload.validate(now)?;
    let signature = key.sign(&payload.canonical_bytes()?).to_bytes();
    let bytes = payload.signed_bytes(&signature)?;
    let entry = Audit {
        operator_id: payload.operator_id,
        request_id: payload.request.request_id,
        approval_id: payload.approval_id,
        action: match payload.request.operation {
            SupportOperation::Create { .. } => "sign_create",
            SupportOperation::Reset { .. } => "sign_reset",
        }
        .into(),
        issued_at: now,
        key_id: payload.request.key_id,
    };
    Ok((bytes, entry))
}
