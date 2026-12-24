use super::*;
use crate::tests::valid_draft;
use ed25519_dalek::{Signer, SigningKey};

const OLD: &str = "correct-horse";
const NEW: &str = "different-horse";

pub(super) fn keys() -> &'static [SupportKey] {
    static KEYS: std::sync::OnceLock<Vec<SupportKey>> = std::sync::OnceLock::new();
    KEYS.get_or_init(|| {
        [
            ("fixture", 7, false),
            ("second", 8, false),
            ("revoked", 9, true),
        ]
        .into_iter()
        .map(|(key_id, seed, revoked)| SupportKey {
            key_id,
            public_key: SigningKey::from_bytes(&[seed; 32])
                .verifying_key()
                .to_bytes(),
            revoked,
        })
        .collect()
    })
}

#[tokio::test]
async fn support_rejects_modified_or_resigned_mismatched_fields_and_expired_requests() {
    let (dir, db, id) = fixture().await;
    let payload = request(&db, &id, reset(&id)).await;
    let bytes = signed(&payload);
    let review = db.inspect_support_approval(&bytes).await.unwrap();
    let mut extra = bytes.clone();
    extra.push(b' ');
    assert!(db.inspect_support_approval(&extra).await.is_err());
    for i in 0..15 {
        let mut p = payload.clone();
        let r = &mut p.request;
        match i {
            0 => r.version += 1,
            1 => r.request_id = Uuid::new_v4().to_string(),
            2 => r.tenant_id = Uuid::new_v4().to_string(),
            3 => r.installation_id = "0".repeat(32),
            4 => r.challenge = STANDARD.encode([1; 32]),
            5 => r.key_id = "unknown".into(),
            6 => r.key_id = "revoked".into(),
            7 => r.created_at -= 1,
            8 => r.expires_at += 1,
            9 => p.issued_at += 86400,
            10 => p.expires_at = p.issued_at,
            11 => p.operator_id.clear(),
            _ => {
                if let SupportOperation::Reset {
                    user_id,
                    username,
                    credential_revision,
                } = &mut r.operation
                {
                    match i {
                        12 => *user_id = Uuid::new_v4().to_string(),
                        13 => username.push('2'),
                        _ => *credential_revision += 1,
                    }
                }
            }
        }
        assert!(
            db.inspect_support_approval(&signed(&p)).await.is_err(),
            "field {i}"
        );
    }
    let mut env: Envelope = parse(&bytes).unwrap();
    env.payload.operator_id.push('2');
    assert!(
        db.inspect_support_approval(&canonical(&env).unwrap())
            .await
            .is_err()
    );
    env.payload = payload.clone();
    env.signature = STANDARD.encode([0; 64]);
    assert!(
        db.inspect_support_approval(&canonical(&env).unwrap())
            .await
            .is_err()
    );
    sqlx::query("UPDATE support_requests SET expires_at=0")
        .execute(db.pool())
        .await
        .unwrap();
    let reopened = Database::connect_existing(dir.path().join("test.db"))
        .await
        .unwrap();
    assert!(reopened.inspect_support_approval(&bytes).await.is_err());
    assert!(reopened.apply_support_approval(&review, NEW).await.is_err());
}

async fn fixture() -> (tempfile::TempDir, Database, String) {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::connect(dir.path().join("test.db")).await.unwrap();
    let id = db.onboard(&valid_draft()).await.unwrap().primary_user_id;
    db.enroll_support(&id, OLD, "fixture").await.unwrap();
    (dir, db, id)
}

async fn request(db: &Database, id: &str, target: SupportTarget) -> ApprovalPayload {
    let request = db
        .create_support_request(id, OLD, "fixture", target)
        .await
        .unwrap();
    ApprovalPayload {
        approval_id: Uuid::new_v4().to_string(),
        operator_id: "operator.1".into(),
        issued_at: request.created_at,
        expires_at: request.expires_at,
        request,
    }
}

fn reset(id: &str) -> SupportTarget {
    SupportTarget::Reset { user_id: id.into() }
}

fn signed(payload: &ApprovalPayload) -> Vec<u8> {
    let signature = SigningKey::from_bytes(&[7; 32]).sign(&payload.canonical_bytes().unwrap());
    payload.signed_bytes(&signature.to_bytes()).unwrap()
}

#[tokio::test]
async fn support_checks_tenant_and_rechecks_key_after_review() {
    let (_dir, db, id) = fixture().await;
    let mut other_tenant = db.clone();
    let mut context = db.branch_context().await.unwrap();
    context.tenant_id = Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO tenants(id,name,proprietor_name,created_at,updated_at) VALUES(?,'Other','Fixture',0,0)").bind(&context.tenant_id).execute(db.pool()).await.unwrap();
    other_tenant.pinned_context = Some(context);
    assert!(
        other_tenant
            .enroll_support(&id, OLD, "second")
            .await
            .is_err()
    );
    assert!(
        other_tenant
            .create_support_request(&id, OLD, "fixture", reset(&id))
            .await
            .is_err()
    );
    db.enroll_support(&id, OLD, "second").await.unwrap();
    let request = db
        .create_support_request(&id, OLD, "second", reset(&id))
        .await
        .unwrap();
    let p = ApprovalPayload {
        approval_id: Uuid::new_v4().to_string(),
        operator_id: "operator.2".into(),
        issued_at: request.created_at,
        expires_at: request.expires_at,
        request,
    };
    assert!(db.inspect_support_approval(&signed(&p)).await.is_err());
    let signature = SigningKey::from_bytes(&[8; 32]).sign(&p.canonical_bytes().unwrap());
    let file = p.signed_bytes(&signature.to_bytes()).unwrap();
    let review = db.inspect_support_approval(&file).await.unwrap();
    sqlx::query("UPDATE support_enrollments SET public_key=zeroblob(32) WHERE key_id='second'")
        .execute(db.pool())
        .await
        .unwrap();
    assert!(db.apply_support_approval(&review, NEW).await.is_err());
    assert!(db.inspect_support_approval(&file).await.is_err());
}

#[tokio::test]
async fn support_admin_only_and_create_exact_roles_once() {
    let (_dir, db, id) = fixture().await;
    for key in ["fixture", "revoked", "unknown"] {
        assert!(db.enroll_support(&id, OLD, key).await.is_err());
    }
    assert!(db.enroll_support(&id, "wrong", "second").await.is_err());
    assert!(
        db.create_support_request(&id, "wrong", "fixture", reset(&id))
            .await
            .is_err()
    );
    let target = SupportTarget::Create {
        username: "staff".into(),
        display_name: "Test Staff".into(),
        branch_id: db.branch_context().await.unwrap().branch_id,
        role_codes: vec!["CASHIER".into()],
    };
    let payload = request(&db, &id, target).await;
    for change in 0..5 {
        let mut other = payload.clone();
        if let SupportOperation::Create {
            username,
            display_name,
            branch_id,
            role_codes,
        } = &mut other.request.operation
        {
            match change {
                0 => username.push('2'),
                1 => display_name.push('2'),
                2 => *branch_id = Uuid::new_v4().to_string(),
                3 => role_codes[0] = "OWNER".into(),
                _ => {
                    other.request.operation = SupportOperation::Reset {
                        user_id: id.clone(),
                        username: "owner".into(),
                        credential_revision: 0,
                    }
                }
            }
        }
        assert!(db.inspect_support_approval(&signed(&other)).await.is_err());
    }
    let bytes = signed(&payload);
    let review = db.inspect_support_approval(&bytes).await.unwrap();
    assert!(db.apply_support_approval(&review, "short").await.is_err());
    db.apply_support_approval(&review, NEW).await.unwrap();
    let staff = db.authenticate("staff", NEW).await.unwrap();
    assert_eq!(staff.role_codes, ["CASHIER"]);
    assert!(
        db.create_support_request(&staff.user_id, NEW, "fixture", reset(&id))
            .await
            .is_err()
    );
    assert!(
        db.enroll_support(&staff.user_id, NEW, "second")
            .await
            .is_err()
    );
    let mut duplicate = request(&db, &id, reset(&id)).await;
    duplicate.approval_id = payload.approval_id;
    assert!(
        db.inspect_support_approval(&signed(&duplicate))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn support_reset_replay_across_pools_and_audit_rollback() {
    let (dir, db, id) = fixture().await;
    let payload = request(&db, &id, reset(&id)).await;
    let bytes = signed(&payload);
    let review = db.inspect_support_approval(&bytes).await.unwrap();
    sqlx::query(
        "CREATE TRIGGER fail BEFORE INSERT ON audit_logs BEGIN SELECT RAISE(ABORT,'test'); END",
    )
    .execute(db.pool())
    .await
    .unwrap();
    assert!(db.apply_support_approval(&review, NEW).await.is_err());
    db.authenticate("owner", OLD).await.unwrap();
    sqlx::query("DROP TRIGGER fail")
        .execute(db.pool())
        .await
        .unwrap();
    let other = Database::connect_existing(dir.path().join("test.db"))
        .await
        .unwrap();
    let (a, b) = tokio::join!(
        db.apply_support_approval(&review, NEW),
        other.apply_support_approval(&review, NEW)
    );
    assert_ne!(a.is_ok(), b.is_ok());
    assert_eq!(
        db.authenticate("owner", NEW).await.unwrap().role_codes,
        ["OWNER"]
    );
    let reopened = Database::connect_existing(dir.path().join("test.db"))
        .await
        .unwrap();
    assert!(reopened.inspect_support_approval(&bytes).await.is_err());
    let audit: String = sqlx::query_scalar(
        "SELECT group_concat(payload_json) FROM audit_logs WHERE event_type LIKE 'support.%'",
    )
    .fetch_one(db.pool())
    .await
    .unwrap();
    for present in ["operator.1", "fixture", &payload.approval_id] {
        assert!(audit.contains(present));
    }
    for absent in [OLD, NEW, &payload.request.challenge] {
        assert!(!audit.contains(absent));
    }
}

#[tokio::test]
async fn support_rechecks_revision_and_activation_after_inspection() {
    let (_dir, db, id) = fixture().await;
    let bytes = signed(&request(&db, &id, reset(&id)).await);
    let review = db.inspect_support_approval(&bytes).await.unwrap();
    for active in [0, 1] {
        sqlx::query("UPDATE users SET is_active=?")
            .bind(active)
            .execute(db.pool())
            .await
            .unwrap();
        assert!(db.apply_support_approval(&review, NEW).await.is_err());
        assert!(db.inspect_support_approval(&bytes).await.is_err());
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT is_active FROM users")
                .fetch_one(db.pool())
                .await
                .unwrap(),
            active
        );
    }
    db.authenticate("owner", OLD).await.unwrap();
}
