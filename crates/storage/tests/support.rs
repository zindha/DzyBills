use dzybills_storage::Database;

#[test]
fn support_operator_fixture_signs_exact_payload() {
    use dzybills_storage::{
        recovery_crypto::verify_support_signature,
        support::{ApprovalPayload, RecoveryRequestFile},
    };
    use ed25519_dalek::{Signer, SigningKey};
    let key = SigningKey::from_bytes(&[7; 32]);
    let public = key.verifying_key().to_bytes();
    assert_eq!(
        public.map(|b| format!("{b:02x}")).concat(),
        include_str!("fixtures/recovery/public-key.hex").trim()
    );
    let fixture = include_str!("fixtures/recovery/request.json")
        .trim_end()
        .as_bytes();
    let payload = ApprovalPayload {
        approval_id: "44444444-4444-4444-8444-444444444444".into(),
        operator_id: "fixture-operator".into(),
        issued_at: 1800000001,
        expires_at: 1800003601,
        request: RecoveryRequestFile::parse(fixture, 1800000001).unwrap(),
    };
    payload.validate(payload.issued_at).unwrap();
    assert!(payload.validate(payload.expires_at).is_err());
    let bytes = payload.canonical_bytes().unwrap();
    let signature = key.sign(&bytes).to_bytes();
    verify_support_signature(&public, &bytes, &signature).unwrap();
    let file = payload.signed_bytes(&signature).unwrap();
    assert!(file.windows(bytes.len()).any(|w| w == bytes));
}

#[test]
fn support_protocol_fixture_roundtrips_without_enabling_any_production_key() {
    use dzybills_storage::support::{RecoveryRequestFile, trusted_support_keys};
    assert!(trusted_support_keys().is_empty());
    let fixture = include_str!("fixtures/recovery/request.json")
        .trim_end()
        .as_bytes();
    let request = RecoveryRequestFile::parse(fixture, 1800000001).unwrap();
    assert_eq!(request.canonical_bytes().unwrap(), fixture);
    assert!(RecoveryRequestFile::parse(fixture, 1800604800).is_err());
    let mut extra = fixture.to_vec();
    extra.push(b' ');
    assert!(RecoveryRequestFile::parse(&extra, 1800000001).is_err());
}

#[tokio::test]
async fn support_migration_starts_unenrolled_with_stable_installation_identity() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fixture.db");
    let db = Database::connect(&path).await.unwrap();
    let identity = "SELECT installation_id FROM support_installation";
    let id: String = sqlx::query_scalar(identity)
        .fetch_one(db.pool())
        .await
        .unwrap();
    assert_eq!(id.len(), 32);
    db.pool().close().await;
    let reopened = Database::connect_existing(&path).await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, String>(identity)
            .fetch_one(reopened.pool())
            .await
            .unwrap(),
        id
    );
    for table in [
        "support_enrollments",
        "support_requests",
        "support_consumed",
    ] {
        assert_eq!(
            sqlx::query_scalar::<_, i64>(&format!("SELECT count(*) FROM {table}"))
                .fetch_one(reopened.pool())
                .await
                .unwrap(),
            0
        );
    }
}
